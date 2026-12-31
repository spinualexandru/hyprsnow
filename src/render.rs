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

            // Column borders sit on whole pixels, so that the software renderer has no partly
            // covered pixels to blend twice there.
            for point in &mut points {
                point.x = (point.x * self.scale).round() / self.scale;
            }

            // How far below the surface the soft edge ends. It is FEATHER wide along the normal,
            // which is a longer way straight down where the snow is steep.
            let feathers: Vec<f32> = points
                .windows(2)
                .map(|pair| {
                    let (ex, ey) = (pair[1].x - pair[0].x, pair[1].y - pair[0].y);
                    FEATHER * ex.hypot(ey) / ex.max(0.001)
                })
                .collect();
            // Room for the soft edge above each point. Both pieces that meet there use the same
            // corner: with one corner each, a gap opens between them wherever the slope changes.
            let headroom = |i: usize| {
                let before = i.checked_sub(1).map_or(0.0, |i| feathers[i]);
                let after = feathers.get(i).copied().unwrap_or(0.0);
                before.max(after) * 0.5
            };

            for (i, pair) in points.windows(2).enumerate() {
                let (a, b) = (pair[0], pair[1]);
                if b.x <= a.x || (pile.y - a.y < 0.05 && pile.y - b.y < 0.05) {
                    continue;
                }
                // The gradient measures depth straight down from the surface, so it has the same
                // value on both sides of a border. Its first stretch fades in from nothing,
                // which antialiases the edge and lets thin snow look thin.
                let (ex, ey) = (b.x - a.x, b.y - a.y);
                let length = ex.hypot(ey);
                let (nx, ny) = (-ey / length, ex / length);
                let feather = feathers[i];
                let depth = SHADE_DEPTH + feather;
                let from = Point::new(a.x, a.y - feather * 0.5);
                // `depth` straight down is this far along the normal.
                let reach = depth * ny;
                let fill = gradient::Linear::new(
                    from,
                    Point::new(from.x + nx * reach, from.y + ny * reach),
                )
                .add_stop(0.0, Color { a: 0.0, ..lit })
                .add_stop(feather / depth, lit)
                .add_stop(1.0, shaded);
                let quad = Path::new(|path| {
                    path.move_to(Point::new(a.x, a.y - headroom(i)));
                    path.line_to(Point::new(b.x, b.y - headroom(i + 1)));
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::PileKey;
    use iced::advanced::Renderer as _;
    use iced::advanced::graphics::geometry::Renderer as _;
    use iced::advanced::renderer::Headless;
    use iced::{Font, Pixels, Size};

    /// Draws the scene over black with the software renderer, which needs no graphics card.
    /// Returns the red channel, row by row.
    fn render(scene: &Scene, cfg: &SnowConfig, scale: f32) -> (usize, Vec<u8>) {
        let mut renderer = iced::futures::executor::block_on(<Renderer as Headless>::new(
            Font::DEFAULT,
            Pixels(16.0),
            Some("tiny-skia"),
        ))
        .unwrap();
        let bounds = Rectangle::with_size(Size::new(scene.width, scene.height));
        let (sprites, piles) = (Sprites::new(cfg), canvas::Cache::new());
        let snow = SnowCanvas {
            scene,
            sprites: &sprites,
            piles: Some(&piles),
            config: cfg,
            time: 0.0,
            scale,
        };
        renderer.reset(bounds);
        for layer in canvas::Program::<()>::draw(
            &snow,
            &(),
            &renderer,
            &Theme::Dark,
            bounds,
            Cursor::Unavailable,
        ) {
            renderer.draw_geometry(layer);
        }
        let (width, height) = (scene.width * scale, scene.height * scale);
        let size = Size::new(width as u32, height as u32);
        let pixels = renderer.screenshot(size, scale, Color::BLACK);
        (
            size.width as usize,
            pixels.chunks(4).map(|pixel| pixel[0]).collect(),
        )
    }

    #[test]
    fn a_disturbed_pile_has_no_seams() {
        // See-through snow, so that pieces which overlap show up as well as ones that gape.
        let cfg = SnowConfig {
            max_opacity: 0.6,
            ..SnowConfig::default()
        };
        let mut scene = Scene::new((0.0, 0.0), 400.0, 200.0, &cfg, 7);
        scene.flakes.clear();
        scene.visibility = 1.0;
        let pile = &mut scene.piles[0];
        assert_eq!(pile.key, PileKey::Ground);
        // Deep snow with a trench cut through it, and loose lumps on the trench floor.
        for (i, height) in pile.bins.iter_mut().enumerate() {
            *height = match i {
                30..70 => 60.0 + (i % 5) as f32 * 3.0,
                _ => 150.0,
            };
        }

        for scale in [1.0, 1.25, 1.5, 2.0] {
            let (width, red) = render(&scene, &cfg, scale);
            let pile = &scene.piles[0];
            // Everything well below the surface has the one color of deep snow.
            let deep = red[red.len() - width];
            for (at, value) in red.iter().enumerate() {
                let (x, y) = ((at % width) as f32 / scale, (at / width) as f32 / scale);
                let lowest = (-4..=4)
                    .map(|i| pile.height_at(x + i as f32 * BIN))
                    .fold(f32::MAX, f32::min);
                if y > pile.y - lowest + SHADE_DEPTH + 2.0 && y < pile.y - 1.0 {
                    assert!(
                        value.abs_diff(deep) <= 2,
                        "seam at ({x}, {y}), scale {scale}: {value} in snow of {deep}"
                    );
                }
            }
        }
    }
}
