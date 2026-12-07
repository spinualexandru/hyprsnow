//! Draws a [`Scene`] onto an iced canvas.
//!
//! Flakes are sprites. Piles are tessellated geometry that changes slowly, so it sits in a
//! cache that the app clears a few times a second.

use crate::config::SnowConfig;
use crate::sim::{BIN, Kind, Pile, Scene, State, noise3};
use crate::sprites::Sprites;
use iced::mouse::Cursor;
use iced::widget::canvas::{self, Frame, Geometry, Path, gradient};
use iced::{Color, Point, Rectangle, Renderer, Theme};

/// Width of the soft top edge of a pile, in pixels.
const FEATHER: f32 = 1.6;
/// Depth over which a pile shades from white to a cool shadow.
const SHADE_DEPTH: f32 = 14.0;

pub struct SnowCanvas<'a> {
    pub scene: &'a Scene,
    pub sprites: &'a Sprites,
    /// Only the surface with nearby flakes draws the accumulated snow.
    pub piles: Option<&'a canvas::Cache>,
    pub config: &'a SnowConfig,
    pub time: f64,
    pub scale: f32,
}

impl SnowCanvas<'_> {
    fn draw_pile(&self, frame: &mut Frame, pile: &Pile, opacity: f32) {
        let [r, g, b] = self.config.color.map(|channel| channel as f32 / 255.0);
        let lit = Color {
            r,
            g,
            b,
            a: opacity,
        };
        let shaded = Color {
            r: r * 0.78,
            g: g * 0.86,
            b: b * 0.97,
            a: opacity,
        };

        // Snow surface, sampled at the middle of every column and smoothed a little. Past the
        // ends there is nothing, or more of the same where a wall holds the snow in.
        let beyond = |i: usize| if pile.walled() { pile.bins[i] } else { 0.0 };
        let height = |i: usize| {
            let at = |j: usize| if pile.open[j] { pile.bins[j] } else { 0.0 };
            let before = if i > 0 { at(i - 1) } else { beyond(i) };
            let after = if i + 1 < pile.bins.len() {
                at(i + 1)
            } else {
                beyond(i)
            };
            0.25 * before + 0.5 * at(i) + 0.25 * after
        };

        let count = pile.bins.len();
        let base = pile.y + 0.5;
        let mut start = 0;
        while start < count {
            if !pile.open[start] {
                start += 1;
                continue;
            }
            let mut end = start;
            while end < count && pile.open[end] {
                end += 1;
            }

            // One run of open columns: ledge level at both ends unless a wall is there, the
            // surface in between, sampled every other column. Snow slopes are gentle, so that
            // is smooth enough.
            let end_height = |i: usize| if pile.walled() { height(i) } else { 0.0 };
            let mut points = Vec::with_capacity((end - start) / 2 + 3);
            points.push(Point::new(
                pile.x + start as f32 * BIN,
                pile.y - end_height(start),
            ));
            for i in (start..end).step_by(2) {
                let (x, surface) = if i + 1 < end {
                    ((i + 1) as f32 * BIN, (height(i) + height(i + 1)) / 2.0)
                } else {
                    ((i as f32 + 0.5) * BIN, height(i))
                };
                points.push(Point::new(pile.x + x, pile.y - surface));
            }
            points.push(Point::new(
                (pile.x + end as f32 * BIN).min(pile.x + pile.width),
                pile.y - end_height(end - 1),
            ));

            for pair in points.windows(2) {
                let (a, b) = (pair[0], pair[1]);
                if pile.y - a.y < 0.05 && pile.y - b.y < 0.05 {
                    continue;
                }
                // The gradient runs along the surface normal. Its first stretch fades in from
                // nothing, which antialiases the edge and lets thin snow look thin.
                let (ex, ey) = (b.x - a.x, b.y - a.y);
                let length = (ex * ex + ey * ey).sqrt().max(0.001);
                let (nx, ny) = (-ey / length, ex / length);
                let span = SHADE_DEPTH + FEATHER;
                let top_a = Point::new(a.x - nx * FEATHER * 0.5, a.y - ny * FEATHER * 0.5);
                let top_b = Point::new(b.x - nx * FEATHER * 0.5, b.y - ny * FEATHER * 0.5);
                let fill = gradient::Linear::new(
                    top_a,
                    Point::new(top_a.x + nx * span, top_a.y + ny * span),
                )
                .add_stop(0.0, Color { a: 0.0, ..lit })
                .add_stop(FEATHER / span, lit)
                .add_stop(1.0, shaded);
                let quad = Path::new(|path| {
                    path.move_to(top_a);
                    path.line_to(top_b);
                    path.line_to(Point::new(b.x, base));
                    path.line_to(Point::new(a.x, base));
                    path.close();
                });
                frame.fill(&quad, fill);
            }
            start = end;
        }
    }

    fn draw_sprite(
        &self,
        frame: &mut Frame,
        kind: Kind,
        center: Point,
        radius: f32,
        rotation: f32,
        opacity: f32,
    ) {
        let Point { x, y } = center;
        let Some((handle, half)) = self.sprites.flake(kind, radius, self.scale) else {
            return;
        };
        let bounds = frame.size();
        if x + half < 0.0 || x - half > bounds.width || y + half < 0.0 || y - half > bounds.height {
            return;
        }
        frame.draw_image(
            Rectangle {
                x: x - half,
                y: y - half,
                width: half * 2.0,
                height: half * 2.0,
            },
            canvas::Image::new(handle.clone())
                .rotation(rotation)
                .opacity(opacity),
        );
    }

    /// Tiny glints that come and go on the surface of the lying snow.
    fn draw_sparkles(&self, frame: &mut Frame, pile: &Pile, opacity: f32) {
        const SPACING: f32 = 56.0;
        let cells = (pile.width / SPACING).ceil() as usize;
        for cell in 0..cells {
            let seed = (cell as f32 * 7.31 + pile.x * 0.013 + pile.y * 0.71) as f64;
            // Each cell lights up for a moment every few seconds, at a new spot each time.
            let clock = self.time * 0.35 + (noise3(seed, 1.5, 0.5) as f64 + 1.0) * 4.0;
            let cycle = clock.floor();
            let glow = (1.0 - ((clock - cycle) as f32 * 6.0 - 1.0).abs()).max(0.0);
            if glow <= 0.0 {
                continue;
            }
            let offset = (noise3(seed, cycle * 0.37, 9.5) + 1.0) * 0.5;
            let x = pile.x + (cell as f32 + offset) * SPACING;
            let height = pile.height_at(x);
            if height < 2.5 || !pile.is_open_at(x) {
                continue;
            }
            let size = 5.0 + 4.0 * glow;
            frame.draw_image(
                Rectangle {
                    x: x - size / 2.0,
                    y: pile.y - height + 1.5 - size / 2.0,
                    width: size,
                    height: size,
                },
                canvas::Image::new(self.sprites.glint().clone()).opacity(glow * opacity),
            );
        }
    }
}

impl<Message> canvas::Program<Message> for SnowCanvas<'_> {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: Cursor,
    ) -> Vec<Geometry> {
        let scene = self.scene;
        let opacity = scene.visibility * self.config.max_opacity;
        if opacity <= 0.0 {
            return Vec::new();
        }

        let mut geometry = Vec::new();
        let (distant, nearby) = scene.flakes.split_at(scene.distant_count);
        let flakes = if let Some(cache) = self.piles {
            geometry.push(cache.draw(renderer, bounds.size(), |frame| {
                for pile in scene.piles.iter().filter(|pile| pile.present) {
                    self.draw_pile(frame, pile, opacity * pile.reveal * 0.96);
                }
            }));
            nearby
        } else {
            distant
        };

        let mut frame = Frame::new(renderer, bounds.size());
        for flake in flakes {
            // A flake resting on the snow is half sunk into it.
            let squash = if matches!(flake.state, State::Landed { .. }) {
                0.85
            } else {
                1.0
            };
            let rotation = match flake.kind {
                Kind::Image(_) => flake.lean(),
                _ => flake.rotation,
            };
            self.draw_sprite(
                &mut frame,
                flake.kind,
                Point::new(flake.x, flake.y),
                flake.radius * squash,
                rotation,
                flake.opacity(self.time) * opacity,
            );
        }
        if self.piles.is_some() {
            for clump in &scene.debris {
                let alpha = clump.opacity(self.time) * opacity;
                self.draw_sprite(
                    &mut frame,
                    Kind::Dot,
                    Point::new(clump.x, clump.y),
                    clump.radius,
                    0.0,
                    alpha,
                );
            }
            for pile in scene.piles.iter().filter(|pile| pile.present) {
                self.draw_sparkles(&mut frame, pile, opacity * pile.reveal);
            }
        }
        geometry.push(frame.into_geometry());
        geometry
    }
}
