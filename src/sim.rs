//! The snow simulation: flakes, wind and the snow that piles up on ledges.
//!
//! Everything here is plain state and math in monitor-local logical pixels. It knows nothing
//! about rendering or Hyprland, which keeps it unit-testable.

use crate::config::{SnowConfig, SnowLayer};
use std::f32::consts::{PI, TAU};
use std::ops::Range;

/// Width of one column of a snow pile, in pixels.
pub const BIN: f32 = 4.0;
/// Flakes live in a band this much wider than the screen so they can drift in and out.
const MARGIN: f32 = 80.0;
/// How fast piles grow at intensity 3, in pixels per second.
const GROWTH: f32 = 0.1;
/// Chance that a flake crossing a window ledge is at the right depth to land on it.
const LEDGE_CHANCE: f32 = 0.12;
const GROUND_CHANCE: f32 = 0.6;
const DEBRIS_MAX: usize = 700;
/// Seconds a landed flake stays visible while it sinks into the pile.
const SETTLE_TIME: f32 = 1.8;
/// Seconds a landed flake takes to melt when piles are disabled.
const BARE_MELT_TIME: f32 = 4.0;

/// Seconds between two rounds of growing and melting. Both are far too slow to need every frame.
const SEASON: f32 = 0.25;
/// Snow that the last column before a drop can hold on to, in pixels.
const LIP: f32 = 2.5;
/// Time a slope takes to slide, in seconds.
const SLIDE_TIME: f32 = 0.1;
/// Seconds a column keeps moving snow after it last had some to move.
const HOLD: f32 = 0.15;
const SLIDE_STEP: f32 = 1.0 / 120.0;
/// How far apart the columns are that hand snow to each other. If only neighbours did, snow would
/// spread like heat, and a tall cliff would take minutes to come down.
const STRIDES: [usize; 6] = [32, 16, 8, 4, 2, 1];

/// The pointer clears a path this wide on either side when it goes through snow.
const PLOUGH: f32 = 10.0;
/// The pointer pushes snow this far ahead of its path, and heaps it up this high.
const WAVE_LENGTH: f32 = 24.0;
const WAVE_HEIGHT: f32 = 14.0;
/// How much of the snow that the pointer throws up spills over the front of the ledge. The rest lands
/// on the pile again.
const SPILL: f32 = 0.8;
/// The most clumps the pointer throws up in one step.
const THROW_MAX: f32 = 14.0;
/// Seconds over which the speed of a ledge is averaged. We do not hear about a dragged window in time
/// with our steps, so from one to the next it stands still or leaps.
const SWAY: f32 = 0.12;
/// A ledge that is suddenly this far away was not dragged there.
const LEAP: f32 = 120.0;
/// Downward pull on loose clumps, in pixels per second squared.
const GRAVITY: f32 = 900.0;

/// The slopes a pile can have, as the height difference between neighbouring columns.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Grip {
    /// Resting material starts to slide above this.
    start: f32,
    /// Sliding material comes to rest below this.
    stop: f32,
}

/// Snow stands at up to 45 degrees and slides back to 32.
const SNOW: Grip = Grip {
    start: 1.0 * BIN,
    stop: 0.625 * BIN,
};
/// Petals and leaves interlock.
const LITTER: Grip = Grip {
    start: 1.25 * BIN,
    stop: 0.75 * BIN,
};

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

/// How steeply a smoother version of [`noise3`] rises along x and along y.
fn slopes(x: f64, y: f64, z: f64) -> (f32, f32) {
    let (xf, yf, zf) = (x.floor(), y.floor(), z.floor());
    let (xi, yi, zi) = (xf as i64 as i32, yf as i64 as i32, zf as i64 as i32);
    let (xj, yj) = (xi.wrapping_add(1), yi.wrapping_add(1));
    // This fade has a smooth slope of its own, so the wind has no creases along the lattice.
    let fade = |t: f32| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
    let slope = |t: f32| 30.0 * t * t * (1.0 - t) * (1.0 - t);
    let (tx, ty, tz) = ((x - xf) as f32, (y - yf) as f32, (z - zf) as f32);
    let (u, v, w) = (fade(tx), fade(ty), fade(tz));

    let plane = |z: i32| {
        let (a, b) = (lattice(xi, yi, z), lattice(xj, yi, z));
        let (c, d) = (lattice(xi, yj, z), lattice(xj, yj, z));
        (lerp(b - a, d - c, v), lerp(c - a, d - b, u))
    };
    let (near, far) = (plane(zi), plane(zi.wrapping_add(1)));
    (
        lerp(near.0, far.0, w) * slope(tx),
        lerp(near.1, far.1, w) * slope(ty),
    )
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
            let (ex, ey) = Self::eddies(x, y, t);
            wx += ex * self.turbulence;
            wy += ey * self.turbulence;
        }

        (wx, wy)
    }

    /// Air that flows along the contour lines of an invisible landscape. It has nowhere to come from
    /// and nowhere to go, so it never sweeps flakes together or leaves holes, as two unrelated
    /// noises for x and y do.
    fn eddies(x: f64, y: f64, t: f64) -> (f32, f32) {
        /// Size of the hills, in pixels. Wider than tall, so air moves more sideways than up.
        const WIDTH: f64 = 360.0;
        const HEIGHT: f64 = 220.0;
        /// Speed times length. Gives about 10 px/s sideways and 6 px/s up and down.
        const STRENGTH: f32 = 2336.0;
        /// How much smaller eddies matter, and how many times smaller they are.
        const FINE: f32 = 0.3;
        const FINER: f64 = 2.1;

        let (x, y) = (x / WIDTH, y / HEIGHT);
        let coarse = slopes(x, y, t * 0.22);
        let fine = slopes(x * FINER + 17.3, y * FINER + 5.9, t * 0.4 + 9.0);
        let fine_share = FINE * FINER as f32;
        (
            STRENGTH * (coarse.1 + fine_share * fine.1) / HEIGHT as f32,
            -STRENGTH * (coarse.0 + fine_share * fine.0) / WIDTH as f32,
        )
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

/// An unbroken row of open columns.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Run {
    start: usize,
    end: usize,
    /// Whether snow falls off at the left and at the right end.
    drop: (bool, bool),
}

/// Something that comes loose from a pile.
#[derive(Clone, Copy, Debug)]
struct Loose {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    /// How much snow it carries, in square pixels.
    area: f32,
    /// The pile whose front it falls down.
    past: Option<PileKey>,
}

/// The way the pointer went in one step.
#[derive(Clone, Copy, Debug)]
struct Stroke {
    from: (f32, f32),
    to: (f32, f32),
    velocity: (f32, f32),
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
    grip: Grip,
    /// Picks the waves that the snow lies in.
    waves: f64,
    runs: Vec<Run>,
    /// Seconds for which each column goes on moving snow. 0 while it rests.
    awake: Vec<f32>,
    /// Snow that slid off the left and the right ends and has not turned into clumps yet.
    shed: (f32, f32),
    /// The same for snow that was shaken off.
    crumbs: f32,
    /// Average height change since the pile was last drawn.
    drift: f32,
    /// Time since the last round of growing and melting.
    season: f32,
    /// Time that still has to be simulated.
    lag: f32,
    /// How far the ledge has moved since the last step, and how fast it moves on average.
    moved: (f32, f32),
    velocity: (f32, f32),
}

impl Pile {
    fn new(key: PileKey, x: f32, y: f32, width: f32, max_height: f32) -> Self {
        let count = Self::columns(width);
        let mut pile = Self {
            key,
            x,
            y,
            width,
            bins: vec![0.0; count],
            open: vec![true; count],
            max_height,
            present: true,
            reveal: 1.0,
            grip: SNOW,
            waves: match key {
                PileKey::Ground => 0.5,
                PileKey::Window(id) => (id >> 4) as u16 as f64 + 0.5,
            },
            runs: Vec::new(),
            awake: vec![0.0; count],
            shed: (0.0, 0.0),
            crumbs: 0.0,
            drift: 0.0,
            // Spread the work of several piles over several frames.
            season: match key {
                PileKey::Ground => 0.0,
                PileKey::Window(id) => (id >> 4) as u8 as f32 / 255.0 * SEASON,
            },
            lag: 0.0,
            moved: (0.0, 0.0),
            velocity: (0.0, 0.0),
        };
        pile.find_runs();
        pile
    }

    fn set_exposed(&mut self, segments: &[(f32, f32)]) {
        for (i, open) in self.open.iter_mut().enumerate() {
            let center = self.x + (i as f32 + 0.5) * BIN;
            *open = segments
                .iter()
                .any(|(start, end)| center >= *start && center < *end);
        }
        self.find_runs();
    }

    fn find_runs(&mut self) {
        let count = self.bins.len();
        let walled = self.walled();
        self.runs.clear();
        let mut start = 0;
        while start < count {
            if !self.open[start] {
                start += 1;
                continue;
            }
            let end = (start..count).find(|i| !self.open[*i]).unwrap_or(count);
            self.runs.push(Run {
                start,
                end,
                drop: (!(walled && start == 0), !(walled && end == count)),
            });
            start = end;
        }
    }

    fn columns(width: f32) -> usize {
        (width / BIN).ceil().max(1.0) as usize
    }

    /// Moves the left end by `dx` and leaves the right end and the snow where they are.
    fn pull(&mut self, dx: f32) {
        let at = |i: f32| {
            let column = (i >= 0.0).then(|| self.bins.get(i as usize)).flatten();
            column.copied().unwrap_or(0.0)
        };
        let sample = |i: usize| {
            let place = i as f32 + dx / BIN;
            lerp(
                at(place.floor()),
                at(place.floor() + 1.0),
                place - place.floor(),
            )
        };
        self.bins = (0..Self::columns(self.width - dx)).map(sample).collect();
        self.resize(self.width - dx);
    }

    fn resize(&mut self, width: f32) {
        let count = Self::columns(width);
        self.bins.resize(count, 0.0);
        self.open.resize(count, true);
        self.awake.resize(count, 0.0);
        self.width = width;
        self.find_runs();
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

    /// All the snow that belongs to this pile, in square pixels.
    #[allow(dead_code)]
    pub fn volume(&self) -> f32 {
        self.bins.iter().sum::<f32>() * BIN + self.shed.0 + self.shed.1 + self.crumbs
    }

    /// Adds a flake that brings `area` square pixels of snow to `x`. The closer the pile is to its
    /// limit, the less of it stays.
    fn deposit(&mut self, x: f32, area: f32) {
        const KERNEL: [f32; 7] = [0.06, 0.12, 0.2, 0.24, 0.2, 0.12, 0.06];
        if self.max_height <= 0.0 {
            return;
        }
        let Some(center) = self.bin_at(x) else { return };
        for (k, weight) in KERNEL.iter().enumerate() {
            let Some(i) = (center + k).checked_sub(KERNEL.len() / 2) else {
                continue;
            };
            if i >= self.bins.len() || !self.open[i] {
                continue;
            }
            let room = (1.0 - self.bins[i] / self.max_height).max(0.0);
            self.bins[i] += area * weight / BIN * room;
        }
        // A fresh bump is local, so it counts for more than its share of the average.
        self.drift += 0.05;
    }

    /// Puts `area` square pixels of snow back onto the open columns around `x`. All of it stays, except
    /// where the pile is far too high already: there it only packs the snow below.
    fn restore(&mut self, x: f32, area: f32) {
        let Some(center) = self.bin_at(x) else { return };
        let Some(run) = self
            .runs
            .iter()
            .find(|run| (run.start..run.end).contains(&center))
        else {
            return;
        };
        let reach = 1 + (area / 60.0) as usize;
        let from = center.saturating_sub(reach).max(run.start);
        let to = (center + reach + 1).min(run.end);
        let share = area / BIN / (to - from) as f32;
        for height in &mut self.bins[from..to] {
            let room = 1.0 - (*height / self.max_height - 1.0) / 0.3;
            *height += share * room.clamp(0.0, 1.0);
        }
        self.drift += 0.05;
    }

    /// Grows and melts the pile.
    fn update(&mut self, dt: f32, time: f64, growth: f32, melt_time: f32) {
        self.season += dt;
        if self.season >= SEASON {
            let passed = std::mem::take(&mut self.season).min(2.0 * SEASON);
            self.grow(passed, time, growth, melt_time);
        }
    }

    /// Lets snow slide while a pointer that moved along `path` ploughs through it. Both advance in small
    /// steps together, or the bank ahead would tumble into the path once per frame and leave a comb.
    /// Returns the snow that was thrown up, in square pixels.
    fn stir(&mut self, dt: f32, path: Option<Stroke>) -> f32 {
        self.lag = (self.lag + dt).min(8.0 * SLIDE_STEP);
        let steps = (self.lag / SLIDE_STEP) as usize;
        let mut flung = 0.0;
        if let Some(Stroke { from, to, velocity }) = path {
            let pieces = steps
                .max(((to.0 - from.0).abs() / BIN).ceil() as usize)
                .clamp(1, 32);
            let at = |i: usize| {
                let t = i as f32 / pieces as f32;
                (lerp(from.0, to.0, t), lerp(from.1, to.1, t))
            };
            for i in 0..pieces {
                flung += self.plough(at(i), at(i + 1), velocity);
                // Spread the slides evenly over the way.
                if (i + 1) * steps / pieces > i * steps / pieces {
                    self.slide();
                }
            }
        } else {
            (0..steps).for_each(|_| self.slide());
        }
        self.lag -= steps as f32 * SLIDE_STEP;
        flung
    }

    fn grow(&mut self, dt: f32, time: f64, growth: f32, melt_time: f32) {
        let before: f32 = self.bins.iter().sum();
        for (i, height) in self.bins.iter_mut().enumerate() {
            if !self.open[i] {
                *height *= (1.0 - dt * 6.0).max(0.0);
                continue;
            }
            let h = *height;
            let along = i as f64 * BIN as f64;
            let grow = if self.max_height > 0.0 && growth > 0.0 {
                // Snow lies in gentle waves, not in a layer of even thickness. Where they are changes
                // so slowly that they have time to form.
                let place = self.waves;
                let wave = noise3(along / 120.0, time * 0.001, place)
                    + 0.5 * noise3(along / 47.0, time * 0.001, place + 40.0);
                let limit = self.max_height * (0.95 + 0.3 * wave.clamp(-1.0, 1.0));
                growth * (1.0 + 0.8 * wave).max(0.1) * (1.0 - h / limit).max(0.0)
            } else {
                0.0
            };
            // Part of the melting does not depend on the height, or thin patches would never go.
            // It is uneven too, so that a thaw opens gaps.
            let patch = 1.0 + 0.3 * noise3(i as f64 * BIN as f64 / 60.0, self.y as f64, 77.7);
            let melt = (h + 0.15 * self.max_height) / melt_time * patch;
            *height = (h + (grow - melt) * dt).max(0.0);
        }

        // Settling rounds off everything in the end, steep or not.
        let creep = (dt * 0.24).min(0.2);
        for run in &self.runs {
            let mut flow = 0.0;
            for i in run.start..run.end {
                let next = if i + 1 < run.end {
                    (self.bins[i] - self.bins[i + 1]) * creep
                } else {
                    0.0
                };
                self.bins[i] += flow - next;
                flow = next;
            }
        }
        let after: f32 = self.bins.iter().sum();
        self.drift += (after - before).abs() / self.bins.len() as f32;
    }

    /// Lets snow slide for one step. It stands until a slope passes `grip.start` and then slides until
    /// the slope is down to `grip.stop`, so what has come to rest stays at rest until it is disturbed.
    ///
    /// Every column gives away at most half of what it has, and nothing is lost on the way.
    fn slide(&mut self) {
        let Grip { start: steep, stop } = self.grip;
        let mut busy = false;
        for run in &self.runs {
            for i in run.start + 1..run.end {
                if (self.bins[i - 1] - self.bins[i]).abs() > steep {
                    self.awake[i - 1] = self.awake[i - 1].max(HOLD);
                    self.awake[i] = self.awake[i].max(HOLD);
                }
            }
            for (drop, i) in [(run.drop.0, run.start), (run.drop.1, run.end - 1)] {
                if drop && self.bins[i] > LIP + steep {
                    self.awake[i] = self.awake[i].max(HOLD);
                }
            }
            busy |= self.awake[run.start..run.end].iter().any(|t| *t > 0.0);
        }
        if !busy {
            return;
        }

        let before = self.bins.clone();
        let mut change = vec![0.0f32; self.bins.len()];
        let rate = 0.25 * (1.0 - (-SLIDE_STEP / SLIDE_TIME).exp());
        for run in &self.runs {
            for stride in STRIDES {
                if run.end - run.start <= stride {
                    continue;
                }
                let bins = &mut self.bins[run.start..run.end];
                let awake = &self.awake[run.start..run.end];
                let change = &mut change[run.start..run.end];
                for i in 0..bins.len() - stride {
                    if awake[i] <= 0.0 && awake[i + stride] <= 0.0 {
                        continue;
                    }
                    let difference = bins[i] - bins[i + stride];
                    let excess = difference.abs() - stop * stride as f32;
                    if excess > 0.0 {
                        let flow = rate * excess * difference.signum();
                        change[i] -= flow;
                        change[i + stride] += flow;
                    }
                }
                for (height, change) in bins.iter_mut().zip(change) {
                    *height += std::mem::take(change);
                }
            }

            let reach = (run.end - run.start).min(STRIDES[0]);
            for j in 0..reach {
                let keep = LIP + stop * j as f32;
                let mut fall = |i: usize, shed: &mut f32| {
                    if self.awake[i] > 0.0 && self.bins[i] > keep {
                        let out = 2.0 * rate * (self.bins[i] - keep);
                        self.bins[i] -= out;
                        *shed += out * BIN;
                    }
                };
                if run.drop.0 {
                    fall(run.start + j, &mut self.shed.0);
                }
                if run.drop.1 {
                    fall(run.end - 1 - j, &mut self.shed.1);
                }
            }

            for awake in &mut self.awake[run.start..run.end] {
                *awake = (*awake - SLIDE_STEP).max(0.0);
            }
            for i in run.start..run.end {
                if (self.bins[i] - before[i]).abs() > 0.01 {
                    self.awake[i] = HOLD;
                    for near in [i.wrapping_sub(1), i + 1] {
                        if (run.start..run.end).contains(&near) {
                            self.awake[near] = self.awake[near].max(HOLD * 0.5);
                        }
                    }
                }
            }
        }
        self.drift += 1.0;
    }

    /// True while snow is sliding.
    fn restless(&self) -> bool {
        self.awake.iter().any(|t| *t > 0.0)
    }

    fn wake(&mut self) {
        self.awake.fill(HOLD);
    }

    /// Clears the path of a disc that moved from `from` to `to`, and pushes the snow ahead of it.
    /// Returns what does not fit there, in square pixels.
    fn plough(&mut self, from: (f32, f32), to: (f32, f32), velocity: (f32, f32)) -> f32 {
        let (left, right) = (from.0.min(to.0) - PLOUGH, from.0.max(to.0) + PLOUGH);
        if right <= self.x || left >= self.x + self.width {
            return 0.0;
        }
        // The height above the ledge at which the disc clears a column, when its middle is at `at`.
        let floor_at = |at: (f32, f32), x: f32| {
            let across = (x - at.0).abs();
            if across >= PLOUGH {
                return f32::INFINITY;
            }
            (self.y - at.1 - (PLOUGH * PLOUGH - across * across).sqrt()).max(0.0)
        };
        let first = ((left - self.x) / BIN).floor().max(0.0) as usize;
        let last = (((right - self.x) / BIN).ceil().max(0.0) as usize).min(self.bins.len());
        let mut freed = 0.0;
        let mut cut = None;
        for i in first..last {
            if !self.open[i] || self.bins[i] <= 0.0 {
                continue;
            }
            let x = self.x + (i as f32 + 0.5) * BIN;
            // Where the disc comes closest on its way past, or at either end if it moves steeply.
            let along = if (to.0 - from.0).abs() > 0.01 {
                ((x - from.0) / (to.0 - from.0)).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let closest = (lerp(from.0, to.0, along), lerp(from.1, to.1, along));
            let floor = floor_at(closest, x)
                .min(floor_at(from, x))
                .min(floor_at(to, x));
            if floor < self.bins[i] {
                freed += (self.bins[i] - floor) * BIN;
                self.bins[i] = floor;
                self.awake[i] = HOLD;
                cut = Some(cut.map_or((i, i), |(a, _): (usize, usize)| (a, i)));
            }
        }
        let Some((first, last)) = cut else {
            return 0.0;
        };

        // A quick pointer throws part of the snow up. The rest is pushed, mostly to where it is going.
        let speed = velocity.0.hypot(velocity.1);
        let mut flung = ((speed - 300.0) / 900.0).clamp(0.0, 0.6) * freed;
        let pushed = freed - flung;
        let ahead = (0.5 + velocity.0 / 60.0).clamp(0.0, 1.0);
        flung += self.heap(last as isize, 1, pushed * ahead);
        flung += self.heap(first as isize, -1, pushed * (1.0 - ahead));
        self.drift += 1.0;
        flung
    }

    /// Heaps `area` up next to the column `edge`, on the side `step` points to. Returns what is too
    /// much: a wave only gets so high before it breaks.
    fn heap(&mut self, edge: isize, step: isize, area: f32) -> f32 {
        if area <= 0.0 {
            return 0.0;
        }
        let run = self
            .runs
            .iter()
            .find(|run| (run.start..run.end).contains(&(edge as usize)));
        let Some(run) = run.copied() else { return area };
        let inside = |i: isize| i >= run.start as isize && i < run.end as isize;
        let length = (WAVE_LENGTH / BIN) as isize;
        // The snow beyond the wave shows how high it was before.
        let beyond: Vec<f32> = (length + 1..=length + 8)
            .map(|k| edge + k * step)
            .filter(|i| inside(*i))
            .map(|i| self.bins[i as usize])
            .collect();
        let level = beyond.iter().sum::<f32>() / beyond.len().max(1) as f32;
        let total: f32 = (1..=length).map(|k| (length + 1 - k) as f32).sum();
        let mut left = area;
        for k in 1..=length {
            let i = edge + k * step;
            if !inside(i) {
                break;
            }
            let height = &mut self.bins[i as usize];
            let share = area / BIN * (length + 1 - k) as f32 / total;
            let added = share.min((level + WAVE_HEIGHT - *height).max(0.0));
            *height += added;
            left -= added * BIN;
            self.awake[i as usize] = HOLD;
        }
        left.max(0.0)
    }
}

/// What a flake looks like. The renderer maps each kind to a sprite.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// A small far-away flake, slightly out of focus.
    Soft,
    /// A crisp round flake.
    Dot,
    /// A lumpy cluster of crystals, which is what most real snowflakes are. One of a few shapes.
    Cluster(u8),
    /// A six-armed crystal, one of a few shapes.
    Crystal(u8),
    /// A big, faint, blurred flake close to the viewer.
    Bokeh,
    /// A user supplied image.
    Image(u16),
}

pub const CLUSTER_SHAPES: usize = 8;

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

/// How a flake is turned towards the viewer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    /// Maps the flake's own plane to the screen, row by row.
    pub matrix: [f32; 4],
    /// How wide it looks across the line it is tipped about, from 0 (edge on) to 1.
    pub width: f32,
    /// True when the viewer sees its back.
    pub back: bool,
}

/// The viewer looks up at what is falling, by this angle in radians. Most things fall lying flat, so seen
/// straight from the side they would show little more than their edges.
const LOOKING_UP: f32 = 0.5;

/// A flake is a thin plate that turns about a level axis. One angle decides its outline, how it glides
/// sideways and how fast it falls, so the three always agree. At 0 the plate lies flat in the air.
#[derive(Clone, Copy)]
struct Tilt {
    phase: f32,
    /// Radians per second.
    rate: f32,
    /// How far it rocks, in radians. `None` turns over and over.
    swing: Option<f32>,
    /// Sine and cosine of the direction of the axis. An axis with a sine of 0 lies along the screen.
    yaw: (f32, f32),
    /// Sine and cosine of how the texture is turned on the plate. Lumps have none: the light on them
    /// comes from the upper left, so they only sway a little and are never upside down.
    texture: Option<(f32, f32)>,
    /// Thickness relative to the width.
    thickness: f32,
    /// Whether the back shows the front mirrored, as it does for a picture.
    two_sided: bool,
    /// Real stars fall flat, so that only their edge would show. These rock about facing the viewer.
    upright: bool,
}

impl Tilt {
    /// Snow rocks while it falls nearly straight. Petals and leaves are thinner, and most of them tumble.
    fn new(rng: &mut Rng, kind: Kind, fall: f32, radius: f32) -> Self {
        let image = matches!(kind, Kind::Image(_));
        let star = matches!(kind, Kind::Crystal(_));
        let sign = if rng.chance(0.5) { 1.0 } else { -1.0 };
        // An axis along the line of sight would hide the face for good.
        let away = if rng.chance(0.5) { 0.0 } else { PI };
        let across = away + sign * rng.range(0.2, 0.9);
        let rocking = Some(rng.range(0.25, 0.6));
        let (swing, strouhal, yaw, thickness) = if image {
            let swing = (!rng.chance(0.6)).then(|| rng.range(0.5, 0.9));
            (swing, 0.16, across, 0.2)
        } else if star {
            (rocking, 0.05, across, 0.2)
        } else {
            // Lumps are nearly as thick as they are wide.
            (rocking, 0.05, rng.range(0.0, TAU), 0.8)
        };
        // Things turn once per so many of their own widths fallen. Capped, because it has to stay calm.
        let frequency = (strouhal * fall / (2.0 * radius)).clamp(0.12, 0.7);
        let sign = if rng.chance(0.5) { 1.0 } else { -1.0 };
        Self {
            phase: rng.range(0.0, TAU),
            rate: sign * TAU * frequency * rng.range(0.75, 1.3),
            swing,
            yaw: yaw.sin_cos(),
            texture: if image || star {
                Some(rng.range(0.0, TAU).sin_cos())
            } else {
                None
            },
            thickness,
            two_sided: image,
            upright: star,
        }
    }

    fn angle(&self) -> f32 {
        match self.swing {
            Some(swing) if self.upright => PI * 0.5 - LOOKING_UP + 1.4 * swing * self.phase.sin(),
            Some(swing) => swing * self.phase.sin(),
            None => self.phase,
        }
    }

    /// Where the plate faces: right, down and towards the viewer.
    fn normal(&self, angle: f32) -> [f32; 3] {
        let (sin, cos) = angle.sin_cos();
        [self.yaw.0 * sin, -cos, -self.yaw.1 * sin]
    }

    /// The average of the squared cosine of the angle.
    fn flatness(&self) -> f32 {
        match self.swing {
            Some(swing) if self.upright => {
                let rocked = 0.5 * (1.4 * swing).sin().powi(2);
                let (sin, cos) = LOOKING_UP.sin_cos();
                sin * sin * (1.0 - rocked) + cos * cos * rocked
            }
            Some(swing) => 1.0 - 0.5 * swing.sin().powi(2),
            None => 0.5,
        }
    }

    fn pose(&self, angle: f32) -> Pose {
        let (sin, cos) = angle.sin_cos();
        let (yaw_sin, yaw_cos) = self.yaw;
        let (up, level) = LOOKING_UP.sin_cos();
        let seen = |[x, y, z]: [f32; 3]| [x, y * level - z * up, y * up + z * level];
        let [nx, ny, nz] = seen(self.normal(angle));
        // Where the plate's own axes end up: right, down and towards the viewer.
        let [ax, ay, az] = seen([yaw_cos, 0.0, yaw_sin]);
        let [bx, by, bz] = seen([-cos * yaw_sin, -sin, cos * yaw_cos]);
        let mut m = [ax, bx, ay, by];
        // A plate with some thickness never gets thinner than that.
        let width = (nz * nz + self.thickness * self.thickness * (1.0 - nz * nz)).sqrt();
        let signed = if self.two_sided && nz < 0.0 {
            -width
        } else {
            width
        };
        let slant = nx.hypot(ny);
        if slant > 1e-4 {
            let across = (nx / slant, ny / slant);
            let own = (az / slant, bz / slant);
            let more = nz - signed;
            m[0] += more * across.0 * own.0;
            m[1] += more * across.0 * own.1;
            m[2] += more * across.1 * own.0;
            m[3] += more * across.1 * own.1;
        }
        let (s, c) = self
            .texture
            .unwrap_or_else(|| (0.4 * self.phase.cos()).sin_cos());
        Pose {
            matrix: [
                m[0] * c + m[1] * s,
                m[1] * c - m[0] * s,
                m[2] * c + m[3] * s,
                m[3] * c - m[2] * s,
            ],
            width,
            back: self.two_sided && nz > 0.0,
        }
    }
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
    pub state: State,
    tilt: Tilt,
    alpha: f32,
    fade: f32,
    fall: f32,
    /// How far it glides sideways when it is tipped over. 1 is what a real plate does.
    glide: f32,
    phase: f32,
    inertia: f32,
    parallax: f32,
    twinkle: f32,
    /// Snow that a clump knocked off a pile carries, in square pixels. Flakes from the sky carry none.
    load: f32,
    /// The pile that a clump falls past, because it went over the front edge.
    past: Option<PileKey>,
}

impl Flake {
    fn new(rng: &mut Rng, cfg: &SnowConfig) -> Self {
        let depth_effect = cfg.depth;
        let depth = rng.unit().powf(1.0 + 0.7 * depth_effect);
        let images = cfg.image_paths.as_ref().map_or(0, Vec::len);
        let bokeh = images == 0 && rng.chance(0.025 * depth_effect);

        let mut radius = lerp(cfg.size_min, cfg.size_max, depth);
        let mut alpha = lerp(lerp(1.0, 0.45, depth_effect), 1.0, depth) * rng.range(0.8, 1.0);
        // Size hardly decides how fast real flakes fall, and how fluffy they are decides a lot.
        let mut fall = lerp(
            cfg.speed_min,
            cfg.speed_max,
            depth * 0.55 + rng.range(0.0, 0.45),
        );

        let kind = if images > 0 {
            Kind::Image(rng.index(images) as u16)
        } else if bokeh {
            radius = cfg.size_max * rng.range(1.8, 3.2);
            alpha = rng.range(0.14, 0.26);
            fall = cfg.speed_max * rng.range(1.15, 1.5);
            Kind::Bokeh
        } else {
            let clusters = if radius < 3.0 { 0.4 } else { 0.75 };
            if cfg.crystals && radius >= 3.5 && rng.chance(0.12) {
                Kind::Crystal(rng.index(3) as u8)
            } else if cfg.crystals && rng.chance(clusters) {
                Kind::Cluster(rng.index(CLUSTER_SHAPES) as u8)
            } else if depth < 0.5 * depth_effect {
                Kind::Soft
            } else {
                Kind::Dot
            }
        };

        Self {
            x: 0.0,
            y: 0.0,
            vx: 0.0,
            vy: fall,
            radius,
            depth: if bokeh { 2.0 } else { depth },
            kind,
            state: State::Falling,
            tilt: Tilt::new(rng, kind, fall, radius),
            alpha,
            fade: 1.0,
            fall,
            glide: cfg.drift / 20.0,
            phase: rng.range(0.0, TAU),
            inertia: if images > 0 {
                rng.range(0.15, 0.25)
            } else {
                lerp(0.25, 0.7, depth)
            },
            parallax: lerp(1.0 - 0.4 * depth_effect, 1.0 + 0.3 * depth_effect, depth),
            twinkle: rng.range(1.2, 3.5),
            load: 0.0,
            past: None,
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

    /// Something that came loose from a pile: a lump of snow, or one of the user's images.
    fn clump(rng: &mut Rng, cfg: &SnowConfig, loose: Loose) -> Self {
        let images = cfg.image_paths.as_ref().map_or(0, Vec::len);
        let fall = rng.range(170.0, 260.0);
        let (kind, radius) = if images > 0 {
            let size = lerp(cfg.size_min, cfg.size_max, rng.unit());
            (Kind::Image(rng.index(images) as u16), size)
        } else {
            let kind = if cfg.crystals {
                Kind::Cluster(rng.index(CLUSTER_SHAPES) as u8)
            } else {
                Kind::Dot
            };
            (kind, (loose.area / PI).sqrt())
        };
        Self {
            x: loose.x,
            y: loose.y,
            vx: loose.vx,
            vy: loose.vy,
            radius,
            depth: 1.0,
            kind,
            state: State::Falling,
            tilt: Tilt::new(rng, kind, fall, radius),
            alpha: rng.range(0.85, 1.0),
            fade: 1.0,
            fall,
            glide: 0.0,
            phase: 0.0,
            inertia: 0.9,
            parallax: 1.0,
            twinkle: 0.0,
            load: loose.area,
            past: loose.past,
        }
    }

    /// Skips the fade that every flake starts with.
    #[allow(dead_code)]
    pub fn appear(&mut self) {
        self.fade = 1.0;
    }

    /// Lets go of whatever the flake was resting on.
    fn release(&mut self) {
        self.state = State::Falling;
        self.vx = 0.0;
        self.vy = 0.0;
    }

    pub fn pose(&self) -> Pose {
        let angle = self.tilt.angle();
        let State::Landed { age, .. } = self.state else {
            return self.tilt.pose(angle);
        };
        // Coming to rest, it lies down.
        let flat = (angle / PI).round() * PI;
        self.tilt.pose(lerp(angle, flat, (age * 12.0).min(1.0)))
    }

    /// Opacity before the user's `max_opacity` is applied.
    pub fn opacity(&self, time: f64) -> f32 {
        let mut opacity = self.alpha * self.fade.clamp(0.0, 1.0);
        if let State::Landed { age, .. } = self.state {
            opacity *= 1.0 - age.clamp(0.0, 1.0);
        }
        let twinkle = (time * self.twinkle as f64 + self.phase as f64).sin();
        opacity * (0.88 + 0.12 * twinkle as f32)
    }

    fn enter_from_top(&mut self, rng: &mut Rng, width: f32) {
        self.x = rng.range(-MARGIN, width + MARGIN);
        self.y = -self.radius * 2.0 - rng.range(0.0, 40.0);
        self.vx = 0.0;
        self.vy = self.fall;
        self.phase = rng.range(0.0, TAU);
        self.tilt.phase = rng.range(0.0, TAU);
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
        self.tilt.phase = (self.tilt.phase + self.tilt.rate * dt) % TAU;

        if self.load > 0.0 {
            // Clumps are heavy. They fly in an arc and hardly care about the air.
            self.vy = (self.vy + GRAVITY * dt).min(self.fall);
            self.vx += (wx - self.vx) * (1.0 - (-dt / self.inertia).exp());
        } else {
            // The air presses on the plate along its normal, so a tipped plate slides sideways. Broadside
            // it falls slower than on edge, and `flatness` keeps its average speed the same.
            let tilt = &self.tilt;
            let [nx, ny, _] = tilt.normal(tilt.angle());
            let mut push = 0.8 * nx * -ny;
            if tilt.swing.is_none() {
                push += 0.2 * tilt.yaw.0 * tilt.rate.signum();
            }
            let target_vx = wx * self.parallax + self.fall * self.glide * push;
            let target_vy =
                self.fall * (1.0 + 0.5 * (tilt.flatness() - ny * ny)) + wy * self.parallax;
            let follow = 1.0 - (-dt / self.inertia).exp();
            self.vx += (target_vx - self.vx) * follow;
            self.vy += (target_vy - self.vy) * follow;
        }

        if let Some(cursor) = cursor {
            let (dx, dy) = (self.x - cursor.x, self.y - cursor.y);
            let distance_sq = dx * dx + dy * dy;
            if distance_sq < cursor.radius * cursor.radius && self.load == 0.0 {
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
) -> Option<(PileKey, f32)> {
    for pile in piles
        .iter_mut()
        .filter(|pile| pile.present && flake.past != Some(pile.key))
    {
        if flake.x < pile.x || flake.x >= pile.x + pile.width {
            continue;
        }
        let surface = pile.y - pile.height_at(flake.x);
        // A clump that flies into a bank of snow from the side is taken in as well.
        let inside = flake.load > 0.0 && foot_before <= pile.y + 1.0;
        if (foot_before >= surface && !inside) || foot < surface || !pile.is_open_at(flake.x) {
            continue;
        }
        if flake.load > 0.0 {
            // Snow that came off a pile goes back onto one, all of it.
            if pile.max_height > 0.0 {
                pile.restore(flake.x, flake.load);
                return Some((pile.key, flake.x - pile.x));
            }
            continue;
        }
        let chance = match pile.key {
            PileKey::Ground => GROUND_CHANCE,
            PileKey::Window(_) => LEDGE_CHANCE,
        };
        if rng.chance(chance) {
            pile.deposit(flake.x, PI * flake.radius * flake.radius * 0.6);
            return Some((pile.key, flake.x - pile.x));
        }
    }
    None
}

/// The size of one loose clump, in square pixels. With images, a clump is one of them.
fn clump_area(cfg: &SnowConfig) -> f32 {
    if cfg.image_paths.is_some() {
        0.6 * (cfg.size_min + cfg.size_max).powi(2)
    } else {
        16.0
    }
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
    /// Where the pointer was in the last step.
    pointer: Option<(f32, f32)>,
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
            pointer: None,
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
            cfg,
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
            cfg,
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
            self.place_pile(key, x, y, width, &segments, cfg.pile_height, cfg);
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
                    self.avalanche(index, 0..usize::MAX, 1.0, (0.0, 0.0), cfg);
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

    #[allow(clippy::too_many_arguments)]
    fn place_pile(
        &mut self,
        key: PileKey,
        x: f32,
        y: f32,
        width: f32,
        segments: &[(f32, f32)],
        max_height: f32,
        cfg: &SnowConfig,
    ) {
        let grip = if cfg.image_paths.is_some() {
            LITTER
        } else {
            SNOW
        };
        let Some(index) = self.piles.iter().position(|pile| pile.key == key) else {
            let mut pile = Pile::new(key, x, y, width, max_height);
            pile.grip = grip;
            pile.set_exposed(segments);
            self.piles.push(pile);
            return;
        };

        let pile = &self.piles[index];
        let (dx, dy) = (x - pile.x, y - pile.y);
        let (count, present) = (pile.bins.len(), pile.present);
        let resized = (pile.width - width).abs() > 0.5;
        // Somebody resizes the window at its left edge. The snow on it stays where it is.
        let pulled = resized && (x + width - pile.x - pile.width).abs() < 0.5;
        let ride = if pulled { (0.0, dy) } else { (dx, dy) };
        // A new layout, for example.
        let leapt = ride.0.hypot(ride.1) >= LEAP;

        // While the ledge is out of sight, its snow just comes along.
        if present && !leapt {
            self.piles[index].moved.0 += ride.0;
            self.piles[index].moved.1 += ride.1;
        }
        // Whatever has no ledge under it any more falls from where it was.
        let lost = if leapt {
            0..count
        } else if pulled {
            0..((dx / BIN).ceil().max(0.0) as usize).min(count)
        } else {
            Pile::columns(width).min(count)..count
        };
        if present && !lost.is_empty() {
            self.avalanche(index, lost, 1.0, (0.0, 0.0), cfg);
        }
        if present && leapt {
            self.piles[index].velocity = (0.0, 0.0);
        }
        for flake in &mut self.flakes {
            if let State::Landed {
                key: on, offset, ..
            } = &mut flake.state
                && *on == key
            {
                if leapt {
                    // Flakes that had just settled on it fall too, instead of riding along.
                    flake.release();
                } else if pulled {
                    *offset -= dx;
                }
            }
        }

        let pile = &mut self.piles[index];
        pile.x = x;
        pile.y = y;
        if pulled {
            pile.pull(dx);
        } else if resized {
            pile.resize(width);
        }
        pile.max_height = max_height;
        pile.grip = grip;
        pile.set_exposed(segments);
        if !pile.present {
            pile.present = true;
            pile.reveal = 0.0;
        }
    }

    /// Snow rides along with a ledge that moves gently. The faster it goes, the more stays behind.
    fn carry(&mut self, dt: f32, cfg: &SnowConfig) {
        let blend = 1.0 - (-dt / SWAY).exp();
        for index in 0..self.piles.len() {
            let pile = &mut self.piles[index];
            let moved = std::mem::take(&mut pile.moved);
            if moved != (0.0, 0.0) {
                pile.wake();
            }
            pile.velocity.0 += (moved.0 / dt - pile.velocity.0) * blend;
            pile.velocity.1 += (moved.1 / dt - pile.velocity.1) * blend;
            let velocity = pile.velocity;
            // So much in a fifth of a second, however many steps that takes.
            let lost = ((velocity.0.hypot(velocity.1) - 250.0) / 900.0).clamp(0.0, 1.0);
            if lost > 0.0 && pile.present {
                let share = 1.0 - (1.0 - lost).powf(dt / 0.2);
                self.avalanche(index, 0..usize::MAX, share, velocity, cfg);
            }
        }
    }

    /// Shakes a share of some `columns` of a pile off a ledge that moves at `velocity`. The snow does
    /// not keep up with it.
    fn avalanche(
        &mut self,
        index: usize,
        columns: Range<usize>,
        share: f32,
        velocity: (f32, f32),
        cfg: &SnowConfig,
    ) {
        let pile = &mut self.piles[index];
        let columns = columns.start..columns.end.min(pile.bins.len());
        let total: f32 = pile.bins[columns.clone()].iter().sum::<f32>() * BIN * share;
        // A few big lumps cost less to draw than many small ones, and nothing gets lost.
        let room = DEBRIS_MAX.saturating_sub(self.debris.len()).max(1);
        let lump = (total / room as f32).max(clump_area(cfg));
        let throw_x = (velocity.0 * 0.3).clamp(-160.0, 160.0);
        let throw_y = (velocity.1 * 0.3).clamp(-120.0, 60.0);
        let mut carried = std::mem::take(&mut pile.crumbs);
        for i in columns {
            let height = &mut pile.bins[i];
            let top = pile.y - *height;
            carried += *height * BIN * share;
            *height *= 1.0 - share;
            while carried >= lump {
                carried -= lump;
                let loose = Loose {
                    x: pile.x + (i as f32 + self.rng.unit()) * BIN,
                    y: self.rng.range(top, pile.y),
                    vx: throw_x + self.rng.range(-35.0, 35.0),
                    vy: throw_y + self.rng.range(-40.0, 30.0),
                    area: lump,
                    past: Some(pile.key),
                };
                self.debris.push(Flake::clump(&mut self.rng, cfg, loose));
            }
        }
        // Too little for a clump. It goes with the next one.
        pile.crumbs = carried;
        self.piles_changed = true;
    }

    /// Snow in the air that came off a pile, in square pixels.
    #[allow(dead_code)]
    pub fn airborne(&self) -> f32 {
        self.debris.iter().map(|clump| clump.load).sum()
    }

    /// Advances the scene by `dt` seconds. `cursor` is in global coordinates.
    pub fn step(&mut self, dt: f32, time: f64, cfg: &SnowConfig, cursor: Option<Cursor>) {
        let target = if self.shown { 1.0 } else { 0.0 };
        let fade = dt / 0.6;
        self.visibility += (target - self.visibility).clamp(-fade, fade);
        if !self.active() {
            return;
        }
        let dt = dt.max(1e-4);
        self.carry(dt, cfg);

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
                        && let Some((key, offset)) = try_land(piles, rng, flake, foot_before, foot)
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
            clump.advance(dt, time, *origin, &wind, None);
            let foot = clump.y + clump.radius * 0.5;
            let landed = clump.vy > 0.0 && try_land(piles, rng, clump, foot_before, foot).is_some();
            !landed && clump.y < *height + 20.0
        });

        let growth = GROWTH * cfg.intensity as f32 / 3.0;
        let lump = clump_area(cfg);
        let mut loose: Vec<Loose> = Vec::new();
        for pile in piles.iter_mut() {
            pile.reveal = (pile.reveal + dt / 0.5).min(1.0);
            let growing = pile.present && pile.max_height > 0.0;
            pile.update(dt, time, if growing { growth } else { 0.0 }, cfg.melt_time);

            let stroke = cursor.filter(|_| pile.present).and_then(|cursor| {
                let to = (cursor.x, cursor.y);
                let from = self.pointer?;
                // A pointer that jumps did not sweep over what lies between.
                let gone = (to.0 - from.0).hypot(to.1 - from.1);
                let velocity = (cursor.vx, cursor.vy);
                (gone > 0.0 && gone < 400.0).then_some(Stroke { from, to, velocity })
            });
            let flung = pile.stir(dt, stroke);
            if let Some(Stroke { to, velocity, .. }) = stroke.filter(|_| flung > 0.0) {
                // A lot of snow comes in bigger clumps and not in more of them.
                let room = DEBRIS_MAX.saturating_sub(debris.len() + loose.len()).max(1);
                let count = ((flung / (lump * 1.5)).ceil().min(THROW_MAX) as usize).min(room);
                let sizes: Vec<f32> = (0..count).map(|_| rng.range(-1.2, 1.2).exp()).collect();
                let total: f32 = sizes.iter().sum();
                let up = (60.0 + 0.35 * velocity.0.hypot(velocity.1)).min(450.0);
                for size in sizes {
                    let x = to.0 + rng.range(-PLOUGH, PLOUGH);
                    loose.push(Loose {
                        x,
                        y: to.1.min(pile.y - pile.height_at(x)) - rng.range(1.0, 6.0),
                        vx: velocity.0.clamp(-900.0, 900.0) * rng.range(0.3, 1.2)
                            + rng.range(-40.0, 40.0),
                        vy: -up * rng.range(0.4, 1.2),
                        area: flung * size / total,
                        past: rng.chance(SPILL).then_some(pile.key),
                    });
                }
            }

            // What slides off an end falls once there is enough of it for a clump.
            for (shed, x, side) in [
                (&mut pile.shed.0, pile.x, -1.0),
                (&mut pile.shed.1, pile.x + pile.width, 1.0),
            ] {
                // If there is too much going on already, it waits.
                while *shed >= lump && pile.present && debris.len() + loose.len() < DEBRIS_MAX {
                    *shed -= lump;
                    loose.push(Loose {
                        x: x + side * rng.range(0.0, 3.0),
                        y: pile.y - rng.range(0.0, LIP),
                        vx: side * rng.range(10.0, 35.0),
                        vy: 10.0,
                        area: lump,
                        past: None,
                    });
                }
            }
            *piles_changed |= pile.present && pile.restless();
        }
        self.pointer = cursor.map(|cursor| (cursor.x, cursor.y));

        for loose in loose {
            debris.push(Flake::clump(rng, cfg, loose));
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

    /// The largest height difference between neighbouring columns.
    fn steepest(pile: &Pile) -> f32 {
        pile.bins
            .windows(2)
            .map(|pair| (pair[0] - pair[1]).abs())
            .fold(0.0, f32::max)
    }

    fn ledge(heights: Vec<f32>) -> Pile {
        let mut pile = Pile::new(
            PileKey::Window(1),
            0.0,
            500.0,
            heights.len() as f32 * BIN,
            400.0,
        );
        pile.bins = heights;
        pile
    }

    fn wait(pile: &mut Pile, seconds: f32, fps: f32) {
        for _ in 0..(seconds * fps).round() as usize {
            pile.stir(1.0 / fps, None);
        }
    }

    #[test]
    fn snow_stands_until_it_is_disturbed_and_then_slides() {
        // A slope of 0.8 is between the one that starts to slide and the one that comes to rest.
        let heap = |i: i32| (120.0 - 3.2 * (i - 40).abs() as f32).max(0.0);
        let mut pile = ledge((0..81).map(heap).collect());
        let before = pile.bins.clone();
        wait(&mut pile, 2.0, 60.0);
        assert_eq!(pile.bins, before);

        // Dig its foot away and all of it comes down.
        pile.bins[10..20].fill(0.0);
        let volume = pile.volume();
        wait(&mut pile, 4.0, 60.0);
        assert!(!pile.restless() && steepest(&pile) <= SNOW.start);
        assert!(
            pile.bins[40] < 110.0,
            "the top still stands {} high",
            pile.bins[40]
        );
        assert!((pile.volume() / volume - 1.0).abs() < 1e-3);
    }

    #[test]
    fn even_tall_cliffs_come_down_quickly() {
        for (height, seconds) in [(18.0, 1.0), (60.0, 1.2), (300.0, 3.0)] {
            let mut pile = ledge(
                (0..500)
                    .map(|i| if i < 250 { height } else { 0.0 })
                    .collect(),
            );
            // Only the cliff in the middle counts, so put walls at the ends.
            pile.key = PileKey::Ground;
            pile.find_runs();
            let volume = pile.volume();
            wait(&mut pile, seconds, 60.0);
            let steepest = steepest(&pile);
            assert!(
                !pile.restless() && steepest <= SNOW.start,
                "{height}: {steepest} is left"
            );
            assert!((pile.volume() / volume - 1.0).abs() < 1e-3);
        }
    }

    #[test]
    fn sliding_loses_nothing_at_any_frame_rate() {
        let mut rng = Rng::new(11);
        for round in 0..40 {
            let mut height = 40.0;
            let heights: Vec<f32> = (0..200)
                .map(|_| {
                    height = (height + rng.range(-30.0, 30.0)).clamp(0.0, 300.0);
                    height
                })
                .collect();
            let shapes = [30.0, 60.0, 144.0].map(|fps| {
                let mut pile = ledge(heights.clone());
                let volume = pile.volume();
                wait(&mut pile, 6.0, fps);
                assert!((pile.volume() / volume - 1.0).abs() < 1e-3, "round {round}");
                assert!(pile.bins.iter().all(|h| *h >= 0.0) && steepest(&pile) <= SNOW.start);
                pile.bins
            });
            for (i, height) in shapes[0].iter().enumerate() {
                for other in &shapes[1..] {
                    assert!((height - other[i]).abs() < 0.5, "round {round}, column {i}");
                }
            }
        }
    }

    #[test]
    fn digging_moves_snow_instead_of_deleting_it() {
        for speed in [150.0, 500.0, 1200.0] {
            let floors = [30.0, 60.0, 144.0].map(|fps: f32| {
                let (mut scene, cfg) = quiet_scene();
                scene.piles[1].max_height = 100.0;
                for (i, height) in scene.piles[1].bins.iter_mut().enumerate() {
                    *height = (i as f32 * 2.0).min((199 - i) as f32 * 2.0).min(40.0);
                }
                let before = all_snow(&scene);
                let frames = (400.0 / speed * fps) as usize;
                for frame in 0..=frames {
                    let x = 400.0 + frame as f32 * speed / fps;
                    let cursor = Cursor {
                        x,
                        y: 385.0,
                        vx: speed,
                        vy: 0.0,
                        radius: 80.0,
                    };
                    scene.step(1.0 / fps, (frame as f32 / fps) as f64, &cfg, Some(cursor));
                    let now = all_snow(&scene) / before;
                    assert!(
                        (now - 1.0).abs() < 2e-3,
                        "{speed} px/s, {fps} fps: {now} of it is left"
                    );
                }
                let pile = &scene.piles[1];
                let highest = pile.bins.iter().cloned().fold(0.0, f32::max);
                assert!(highest < 40.0 + WAVE_HEIGHT * 2.0, "a wave of {highest}");
                // The pointer went 15 pixels above the ledge and is 10 pixels thick.
                let path = &pile.bins[70..130];
                path.iter().sum::<f32>() / path.len() as f32
            });
            let spread = (floors[0] - floors[1])
                .abs()
                .max((floors[1] - floors[2]).abs());
            assert!(
                floors[1] < 20.0 && spread < 3.0,
                "{speed} px/s: the path is {floors:?} high"
            );
        }
    }

    #[test]
    fn a_tipped_flake_is_squeezed_along_one_direction_only() {
        let mut rng = Rng::new(2);
        for kind in [Kind::Cluster(0), Kind::Crystal(0), Kind::Image(0)] {
            for _ in 0..500 {
                let tilt = Tilt::new(&mut rng, kind, 50.0, 4.0);
                let Pose {
                    matrix: [a, b, c, d],
                    width,
                    ..
                } = tilt.pose(rng.range(-PI, PI));
                // The two singular values of the matrix.
                let (sum, product) = (a * a + b * b + c * c + d * d, (a * d - b * c).abs());
                let root = (sum * sum - 4.0 * product * product).max(0.0).sqrt();
                let (long, short) = (
                    ((sum + root) / 2.0).sqrt(),
                    ((sum - root) / 2.0).max(0.0).sqrt(),
                );
                assert!(
                    (long - 1.0).abs() < 2e-3 && (short - width).abs() < 2e-3,
                    "{long}, {short}"
                );
                assert!(width >= tilt.thickness - 1e-4 && width <= 1.0 + 1e-4);
            }
        }
    }

    #[test]
    fn tilting_does_not_change_how_fast_flakes_fall_on_average() {
        let images = SnowConfig {
            image_paths: Some(vec!["petal".into()]),
            ..SnowConfig::default()
        };
        for cfg in [SnowConfig::default(), images] {
            let still_air = Wind {
                base: 0.0,
                gusts: 0.0,
                turbulence: 0.0,
            };
            let mut rng = Rng::new(9);
            for fps in [30.0, 144.0] {
                for _ in 0..60 {
                    let mut flake = Flake::new(&mut rng, &cfg);
                    let frames = (60.0 * fps) as usize;
                    let mut fastest = 0.0f32;
                    for _ in 0..frames {
                        flake.advance(1.0 / fps, 0.0, (0.0, 0.0), &still_air, None);
                        fastest = fastest.max(flake.vx.abs());
                    }
                    let average = flake.y / 60.0 / flake.fall;
                    assert!(
                        (average - 1.0).abs() < 0.03,
                        "{:?} falls at {average}",
                        flake.kind
                    );
                    assert!(
                        fastest < 0.6 * flake.fall,
                        "{:?} glides at {fastest}",
                        flake.kind
                    );
                }
            }
        }
    }

    #[test]
    fn the_wind_has_no_sources_and_no_sinks() {
        let mut rng = Rng::new(4);
        let mut point = || {
            (
                rng.range(0.0, 4000.0) as f64,
                rng.range(0.0, 2000.0) as f64,
                rng.range(0.0, 900.0) as f64,
            )
        };
        let (mut spread, mut swirl) = (0.0, 0.0);
        let (mut across, mut down) = (0.0, 0.0);
        const POINTS: usize = 20_000;
        for _ in 0..POINTS {
            let (x, y, t) = point();
            let step = 0.5;
            let (left, right) = (Wind::eddies(x - step, y, t), Wind::eddies(x + step, y, t));
            let (above, below) = (Wind::eddies(x, y - step, t), Wind::eddies(x, y + step, t));
            spread += ((right.0 - left.0) + (below.1 - above.1)).powi(2);
            swirl += ((right.1 - left.1) - (below.0 - above.0)).powi(2);
            let (wx, wy) = Wind::eddies(x, y, t);
            across += wx * wx;
            down += wy * wy;
        }
        assert!(
            (spread / swirl).sqrt() < 0.02,
            "{} of the wind is not swirl",
            (spread / swirl).sqrt()
        );
        let typical = |sum: f32| (sum / POINTS as f32).sqrt();
        assert!(
            (typical(across) - 9.6).abs() < 0.8,
            "{} px/s sideways",
            typical(across)
        );
        assert!(
            (typical(down) - 5.9).abs() < 0.5,
            "{} px/s up and down",
            typical(down)
        );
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
        assert!(pile.bins[0] <= LIP + SNOW.start + 0.5);
        assert!(steepest(pile) <= SNOW.start + 0.5);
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

    /// A scene in which nothing falls, grows or melts, with 8 pixels of snow on one window.
    fn quiet_scene() -> (Scene, SnowConfig) {
        let cfg = SnowConfig {
            intensity: 0,
            melt_time: 1e9,
            ..SnowConfig::default()
        };
        let mut scene = scene(&cfg);
        scene.flakes.clear();
        let windows = [window(1, 200.0, 400.0, 800.0, 300.0)];
        scene.set_windows(&windows, &[1], Decor::default(), 0.0, &cfg);
        scene.piles[1].bins.fill(8.0);
        (scene, cfg)
    }

    fn all_snow(scene: &Scene) -> f32 {
        scene.piles.iter().map(Pile::volume).sum::<f32>() + scene.airborne()
    }

    #[test]
    fn snow_rides_a_window_that_moves_gently_and_stays_behind_when_it_is_yanked_away() {
        // Seconds for a drag over 300 pixels, and the least and the most snow that may be left after it.
        for (seconds, least, most) in [(2.0, 0.95, 1.0), (0.4, 0.05, 0.6), (0.2, 0.0, 0.05)] {
            // Hyprland gets asked where the window is at its own pace: now and then twice between two
            // steps and sometimes not at all, or only five times a second.
            for pace in [1.0 / 60.0, 0.007, 0.0163, 0.023, 0.2] {
                if pace > seconds / 3.0 {
                    continue;
                }
                let (mut scene, cfg) = quiet_scene();
                let before = all_snow(&scene);
                let mut asked = 0.0;
                for frame in 0..(seconds * 60.0) as usize + 60 {
                    let time = frame as f32 / 60.0;
                    while asked <= time {
                        let x = 200.0 + 300.0 * (asked / seconds).min(1.0);
                        let windows = [window(1, x, 400.0, 800.0, 300.0)];
                        scene.set_windows(&windows, &[1], Decor::default(), 0.0, &cfg);
                        asked += pace;
                    }
                    scene.step(1.0 / 60.0, time as f64, &cfg, None);
                }
                let left = scene.piles[1].volume() / before;
                assert!(
                    (least..=most).contains(&left),
                    "{seconds} s, asked every {pace} s: {left} is left"
                );
                let kept = all_snow(&scene) / before;
                assert!(
                    (kept - 1.0).abs() < 0.01,
                    "{seconds} s, asked every {pace} s: {kept} of the snow is left"
                );
            }
        }

        // A new layout moves windows at once.
        let (mut scene, cfg) = quiet_scene();
        let windows = [window(1, 900.0, 400.0, 800.0, 300.0)];
        scene.set_windows(&windows, &[1], Decor::default(), 0.0, &cfg);
        assert!(scene.piles[1].is_empty() && scene.debris.len() > 50);
    }

    #[test]
    fn a_window_that_loses_some_of_its_snow_loses_it_everywhere() {
        let (mut scene, cfg) = quiet_scene();
        // So little that no frame shakes off whole clumps only.
        scene.piles[1].bins.fill(2.0);
        let mut fallen = Vec::new();
        for frame in 0..60 {
            // 500 px/s, which shakes a part of it off.
            let x = 200.0 + frame as f32 * 500.0 / 60.0;
            let windows = [window(1, x, 400.0, 800.0, 300.0)];
            scene.set_windows(&windows, &[1], Decor::default(), 0.0, &cfg);
            let known = scene.debris.len();
            scene.step(1.0 / 60.0, frame as f64 / 60.0, &cfg, None);
            fallen.extend(scene.debris.iter().skip(known).map(|clump| clump.x - x));
        }
        assert!(fallen.len() > 40, "{}", fallen.len());
        let near_the_end = fallen.iter().filter(|x| **x < 10.0).count() as f32;
        let share = near_the_end / fallen.len() as f32;
        assert!(share < 0.08, "{share} of it at the left end");
    }

    #[test]
    fn snow_stays_where_it_is_when_a_window_is_resized() {
        let hill = |x: f32| 4.0 + 3.0 * ((x - 200.0) / 60.0).sin();
        let heaped = || {
            let (mut scene, cfg) = quiet_scene();
            for (i, bin) in scene.piles[1].bins.iter_mut().enumerate() {
                *bin = hill(200.0 + (i as f32 + 0.5) * BIN);
            }
            (scene, cfg)
        };
        // How far the left and the right edge go in the end, and how much of the window is left.
        for (left, right) in [(-90.0, 0.0), (90.0, 0.0), (0.0, 90.0), (0.0, -90.0)] {
            let (mut scene, cfg) = heaped();
            let before = all_snow(&scene);
            for step in 1..=30 {
                let part = step as f32 / 30.0;
                let (x, end) = (200.0 + left * part, 1000.0 + right * part);
                let windows = [window(1, x, 400.0, end - x, 300.0)];
                scene.set_windows(&windows, &[1], Decor::default(), 0.0, &cfg);
            }
            let pile = &scene.piles[1];
            for x in [320.0, 500.0, 700.0, 880.0] {
                let height = pile.height_at(x);
                assert!(
                    (height - hill(x)).abs() < 0.6,
                    "{left} {right}: {height} instead of {} at {x}",
                    hill(x)
                );
            }
            let kept = all_snow(&scene) / before;
            assert!((kept - 1.0).abs() < 0.01, "{left} {right}: {kept} is left");
            // What was on the part that went away falls from there and not from the new end.
            let cut = left > 0.0 || right < 0.0;
            assert_eq!(scene.debris.len() > 10, cut, "{left} {right}");
            let at = |clump: &Flake| clump.x < 295.0 || clump.x > 905.0;
            assert!(scene.debris.iter().all(at), "{left} {right}");
        }
    }

    #[test]
    fn there_is_a_limit_to_loose_clumps_and_the_rest_waits() {
        let (mut scene, cfg) = quiet_scene();
        scene.piles[1].max_height = 400.0;
        scene.piles[1].bins.fill(300.0);
        let before = all_snow(&scene);
        for frame in 0..240 {
            scene.step(1.0 / 60.0, frame as f64 / 60.0, &cfg, None);
            assert!(scene.debris.len() <= DEBRIS_MAX, "{}", scene.debris.len());
            if frame == 10 {
                let kept = all_snow(&scene) / before;
                assert!((kept - 1.0).abs() < 0.01, "{kept} is left");
            }
        }
    }

    #[test]
    fn without_crystals_there_are_only_round_flakes() {
        for crystals in [true, false] {
            let (_, quiet) = quiet_scene();
            let cfg = SnowConfig {
                crystals,
                size_max: 9.0,
                intensity: 10,
                ..quiet
            };
            let mut scene = scene(&cfg);
            let windows = [window(1, 200.0, 400.0, 800.0, 300.0)];
            scene.set_windows(&windows, &[1], Decor::default(), 0.0, &cfg);
            // Far too much snow, so that clumps come loose as well.
            scene.piles[1].max_height = 400.0;
            scene.piles[1].bins.fill(300.0);
            for frame in 0..30 {
                scene.step(1.0 / 60.0, frame as f64 / 60.0, &cfg, None);
            }
            let ragged = |f: &&Flake| matches!(f.kind, Kind::Cluster(_) | Kind::Crystal(_));
            let count = |flakes: &[Flake]| flakes.iter().filter(ragged).count();
            assert!(scene.flakes.len() > 100 && scene.debris.len() > 10);
            assert_eq!(count(&scene.flakes) > 0, crystals);
            assert_eq!(count(&scene.debris) > 0, crystals);
        }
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
