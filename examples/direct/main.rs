//! Prototype: the overlay as a plain Wayland client, without iced.
//!
//! It runs the real simulation and tells the compositor exactly where the snow changed the picture.
//! Takes the same options as hyprsnow and reads the same config file. A few environment variables are for
//! experiments:
//!
//! - `SNOW_BACKEND`: `shm` draws on the processor. That also happens where there is no OpenGL ES 3.
//! - `SNOW_DAMAGE`: `full`, or `HEIGHT:GAP` for bands of that many rows in which spans closer than
//!   the gap are joined
//! - `SNOW_STILL`: how many pixels a flake may move before it is drawn again
//! - `SNOW_IDLE`: stop after so many seconds without any input
//! - `SNOW_STATS`: print what a frame costs
#![allow(dead_code)]

#[path = "../../src/cli.rs"]
mod cli;
#[path = "../../src/config.rs"]
mod config;
#[path = "../../src/hyprland.rs"]
mod hyprland;
#[path = "../../src/sim.rs"]
mod sim;
#[path = "../../src/sprites.rs"]
mod sprites;

mod gpu;
mod lanes;
mod paint;
mod pile;
mod raster;
mod wayland;

use clap::Parser;
use config::{SnowConfig, SnowLayer};
use gpu::{Gpu, Stage};
use hyprland::{MonitorInfo, World};
use paint::{Painter, Part};
use sim::{Cursor, Scene};
use smithay_client_toolkit::shell::wlr_layer::Layer;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use wayland::{News, Pane, Plan, Stats, Tuning, Wayland};

/// Longest step the simulation takes at once. Keeps a stall from flinging flakes around.
const MAX_STEP: f32 = 0.05;
/// How often to look for news from Hyprland while there is nothing to draw.
const REST: Duration = Duration::from_millis(200);

/// Reads `NAME`, if it is set.
fn setting<T: std::str::FromStr>(name: &str) -> Option<T> {
    let text = std::env::var(name).ok()?;
    Some(
        text.parse()
            .unwrap_or_else(|_| panic!("{name}={text} makes no sense")),
    )
}

/// The layers to draw on, and what belongs on each.
fn layers(layer: SnowLayer) -> &'static [(Layer, Part)] {
    match layer {
        SnowLayer::Background => &[(Layer::Background, Part::Everything)],
        SnowLayer::Bottom => &[(Layer::Bottom, Part::Everything)],
        SnowLayer::Top => &[(Layer::Top, Part::Everything)],
        SnowLayer::Overlay => &[(Layer::Overlay, Part::Everything)],
        SnowLayer::Both => &[
            (Layer::Bottom, Part::Distant),
            (Layer::Overlay, Part::Nearby),
        ],
    }
}

/// The snow on one monitor.
struct Monitor {
    info: MonitorInfo,
    scene: Scene,
    painter: Painter,
    /// What the GPU needs to know of the painter.
    stage: Option<Stage>,
    /// None while the snow is hidden. A surface that shows nothing still costs something, and keeps
    /// fullscreen games from getting the screen to themselves.
    panes: Vec<Pane>,
}

struct App {
    gpu: Option<Rc<Gpu>>,
    config: SnowConfig,
    world: World,
    monitors: Vec<Monitor>,
    seed: u64,
    /// The user has gone away.
    idle: bool,
    tuning: Tuning,
}

impl App {
    /// Brings the monitors and their surfaces in line with the config and with what Hyprland says.
    fn sync(&mut self, wayland: &Wayland) {
        let config = &self.config;
        let wanted =
            |info: &MonitorInfo| config.monitors.is_empty() || config.monitors.contains(&info.name);
        let infos: Vec<MonitorInfo> = self
            .world
            .monitors
            .iter()
            .filter(|m| wanted(m))
            .cloned()
            .collect();
        self.monitors
            .retain(|monitor| infos.iter().any(|info| info.name == monitor.info.name));
        for info in infos {
            let index = self
                .monitors
                .iter()
                .position(|monitor| monitor.info.name == info.name);
            let index = index.unwrap_or_else(|| {
                self.seed = self.seed.wrapping_add(0x9e37_79b9);
                let origin = (info.x, info.y);
                self.monitors.push(Monitor {
                    scene: Scene::new(origin, info.width, info.height, config, self.seed),
                    painter: Painter::new(config, info.scale),
                    stage: None,
                    info: info.clone(),
                    panes: Vec::new(),
                });
                self.monitors.len() - 1
            });
            let monitor = &mut self.monitors[index];
            monitor.scene.origin = (info.x, info.y);
            monitor.scene.set_shown(
                (config.show_on_fullscreen || !info.fullscreen) && !info.dark && !self.idle,
            );
            let world = &self.world;
            monitor.scene.set_windows(
                &world.windows,
                &world.alive,
                world.decor,
                info.reserved_bottom,
                config,
            );
            monitor.info = info;

            let layers = if monitor.scene.active() {
                layers(config.layer)
            } else {
                &[]
            };
            monitor
                .panes
                .retain(|pane| layers.contains(&(pane.layer, pane.part)));
            let output = wayland.output(&monitor.info.name);
            for &(layer, part) in layers {
                if monitor.panes.iter().any(|pane| pane.layer == layer) {
                    continue;
                }
                // A monitor that was just plugged in may not have a name yet. Try again next time.
                if output.is_some() || monitor.info.name.is_empty() {
                    let plan = Plan {
                        namespace: hyprland::NAMESPACE,
                        output: output.as_ref(),
                        layer,
                        part,
                        scale: monitor.info.scale,
                    };
                    let pane = Pane::open(wayland, self.gpu.as_ref(), plan);
                    monitor.panes.push(pane);
                }
            }
        }
    }

    fn apply_config(&mut self, config: SnowConfig) {
        let old = std::mem::replace(&mut self.config, config);
        hyprland::TRACK_CURSOR.store(self.config.cursor, Ordering::Relaxed);
        for monitor in &mut self.monitors {
            monitor.scene.apply_config(&old, &self.config);
            // Everything looks different now, so start from an empty buffer too.
            let scale = monitor.painter.scale();
            monitor.painter = Painter::new(&self.config, scale);
            monitor.stage = None;
            monitor.panes.iter_mut().for_each(Pane::start_over);
        }
    }

    /// Takes note of what the compositor said. Returns whether that changes which surfaces we need.
    fn hear(&mut self, news: News) -> bool {
        let surface = match &news {
            News::Idle(idle) => {
                self.idle = *idle;
                return true;
            }
            News::Outputs => return true,
            News::Size(surface, _)
            | News::Scale(surface, _)
            | News::Ready(surface)
            | News::Closed(surface) => surface,
        };
        let Some((monitor, index)) = self.monitors.iter_mut().find_map(|monitor| {
            let index = monitor.panes.iter().position(|pane| pane.owns(surface))?;
            Some((monitor, index))
        }) else {
            return false;
        };
        let pane = &mut monitor.panes[index];
        match news {
            News::Size(_, size) => {
                pane.resize(size, pane.scale);
                let (width, height) = (size.0 as f32, size.1 as f32);
                monitor.scene.resize(width, height, &self.config);
            }
            News::Scale(_, scale) => match pane.size {
                Some(size) => pane.resize(size, scale),
                None => pane.scale = scale,
            },
            News::Ready(_) => pane.waiting = false,
            News::Closed(_) => {
                monitor.panes.remove(index);
                return true;
            }
            News::Idle(_) | News::Outputs => {}
        }
        false
    }

    fn active(&self) -> bool {
        self.monitors.iter().any(|monitor| monitor.scene.active())
    }

    /// True when some surface could take a new picture.
    fn ready(&self) -> bool {
        self.monitors
            .iter()
            .flat_map(|monitor| &monitor.panes)
            .any(Pane::ready)
    }

    fn draw(
        &mut self,
        dt: f32,
        time: f64,
        now: Instant,
        cursor: Option<Cursor>,
        stats: &mut Stats,
    ) {
        for monitor in &mut self.monitors {
            if !monitor.scene.active() || !monitor.panes.iter().any(Pane::ready) {
                continue;
            }
            let began = Instant::now();
            monitor.scene.step(dt, time, &self.config, cursor);
            stats.step += began.elapsed();
            if let Some(pane) = monitor
                .panes
                .first()
                .filter(|pane| pane.scale != monitor.painter.scale())
            {
                monitor.painter = Painter::new(&self.config, pane.scale);
                monitor.stage = None;
            }
            monitor
                .painter
                .update_piles(&monitor.scene, &self.config, now);
            monitor.scene.piles_changed = false;
            for pane in monitor.panes.iter_mut().filter(|pane| pane.ready()) {
                let items = monitor.painter.arrange(
                    &monitor.scene,
                    &self.config,
                    time,
                    self.tuning.still,
                    pane.shown(),
                    pane.part,
                );
                let stage = &mut monitor.stage;
                pane.show(&monitor.painter, stage, items, self.tuning, stats);
            }
            if !monitor.scene.active() {
                // It has just faded out completely.
                monitor.panes.clear();
            }
        }
        stats.frames += 1;
    }
}

fn main() {
    let config = config::load(cli::Args::parse());
    hyprland::TRACK_CURSOR.store(config.cursor, Ordering::Relaxed);
    let damage: String = setting("SNOW_DAMAGE").unwrap_or_else(|| "64:128".into());
    let tuning = Tuning {
        bands: damage
            .split_once(':')
            .map(|(band, gap)| (band.parse().expect("a height"), gap.parse().expect("a gap"))),
        still: setting("SNOW_STILL"),
    };
    let (mut wayland, mut queue) = Wayland::connect(setting("SNOW_IDLE").map(Duration::from_secs));
    let gpu = match setting::<String>("SNOW_BACKEND").as_deref() {
        Some("shm") => None,
        _ => Gpu::open(&wayland.connection)
            .inspect_err(|error| eprintln!("drawing on the processor: {error}"))
            .ok(),
    };
    let print = std::env::var_os("SNOW_STATS").is_some();
    if let Some(gpu) = gpu.as_ref().filter(|_| print) {
        eprintln!("drawing with {}", gpu.name());
    }
    let mut app = App {
        gpu,
        config,
        world: World::default(),
        monitors: Vec::new(),
        seed: Instant::now().elapsed().as_nanos() as u64 ^ std::process::id() as u64,
        idle: false,
        tuning,
    };
    let (mut worlds, mut configs) = (hyprland::worlds(), config::changes());
    let mut pointer = Pointer::default();
    let (mut last, mut next) = (Instant::now(), Instant::now());
    let mut time = 0.0f64;
    let mut stats = Stats::default();

    loop {
        let active = app.active();
        hyprland::set_animating(active || app.monitors.is_empty());
        if app.ready() {
            // Nothing here needs an answer before the next frame, so sleep right through to it.
            std::thread::sleep(next.saturating_duration_since(Instant::now()));
            wayland.listen(&mut queue, Duration::ZERO);
        } else {
            // The monitor is off, slower than we are, or covered.
            wayland.listen(&mut queue, REST);
        }

        let mut stirred = false;
        while let Ok(config) = configs.try_recv() {
            app.apply_config(config);
            stirred = true;
        }
        while let Ok(world) = worlds.try_recv() {
            app.world = world;
            stirred = true;
        }
        for news in std::mem::take(&mut wayland.news) {
            stirred |= app.hear(news);
        }
        if stirred {
            app.sync(&wayland);
        }

        let now = Instant::now();
        if !app.ready() || now < next {
            continue;
        }
        // Without a limit, the compositor sets the pace.
        let period = match app.config.fps {
            0 => Duration::ZERO,
            fps => Duration::from_secs_f64(1.0 / fps as f64),
        };
        next = (next + period).max(now);
        let dt = now.duration_since(last).as_secs_f32().min(MAX_STEP);
        last = now;
        time += dt as f64;
        let cursor = app
            .config
            .cursor
            .then(|| pointer.update(now))
            .flatten()
            .map(|(x, y, vx, vy)| Cursor {
                x,
                y,
                vx,
                vy,
                radius: app.config.cursor_radius,
            });
        app.draw(dt, time, now, cursor, &mut stats);
        if print {
            stats.report();
        }
    }
}

/// The same smoothing the app uses.
#[derive(Default)]
struct Pointer {
    sample: u32,
    position: (f32, f32),
    velocity: (f32, f32),
    seen: Option<Instant>,
}

impl Pointer {
    fn update(&mut self, now: Instant) -> Option<(f32, f32, f32, f32)> {
        let (sample, x, y) = hyprland::cursor()?;
        if sample != self.sample {
            self.velocity = match self.seen.map(|seen| now.duration_since(seen)) {
                Some(gap) if gap <= Duration::from_millis(500) => {
                    let elapsed = gap.as_secs_f32().max(0.005);
                    let fresh = |new: f32, old: f32| (new - old) / elapsed;
                    (
                        self.velocity.0 * 0.4 + fresh(x, self.position.0) * 0.6,
                        self.velocity.1 * 0.4 + fresh(y, self.position.1) * 0.6,
                    )
                }
                _ => (0.0, 0.0),
            };
            self.sample = sample;
            self.position = (x, y);
            self.seen = Some(now);
        }
        Some((
            self.position.0,
            self.position.1,
            self.velocity.0,
            self.velocity.1,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paint::mark_changes;
    use crate::raster::{Bands, Canvas, Rect};
    use crate::sim::{Decor, WindowRect};

    const SIZE: (i32, i32) = (1280, 720);

    fn canvas(pixels: &mut [u32]) -> Canvas<'_> {
        Canvas {
            pixels,
            width: SIZE.0,
            height: SIZE.1,
        }
    }

    /// Partial repaints must leave nothing behind and must not hide anything from the compositor.
    #[test]
    fn partial_repaints_match_full_ones() {
        let config = SnowConfig {
            intensity: 6,
            pile_height: 60.0,
            gusts: 2.0,
            ..SnowConfig::default()
        };
        for (band, gap, still) in [(64, 128, None), (16, 0, Some(0.0)), (48, 200, Some(1.5))] {
            let mut scene = Scene::new((0.0, 0.0), SIZE.0 as f32, SIZE.1 as f32, &config, 7);
            let window = |x: f32| WindowRect {
                id: 1,
                x,
                y: 300.0,
                w: 600.0,
                h: 300.0,
                rank: 0,
                floating: false,
                focus: 0,
            };
            let mut painter = Painter::new(&config, 1.0);
            let mut everything = Bands::new(SIZE.0, SIZE.1, band, gap);
            everything.mark(Rect {
                x0: 0,
                y0: 0,
                x1: SIZE.0,
                y1: SIZE.1,
            });
            everything.settle();
            let mut area = Bands::new(SIZE.0, SIZE.1, band, gap);
            let count = (SIZE.0 * SIZE.1) as usize;
            let (mut kept, mut fresh, mut last) =
                (vec![0u32; count], vec![0u32; count], vec![0u32; count]);
            let mut shown = Vec::new();
            let mut version = 0;
            let start = Instant::now();
            let mut covered = 0i64;
            for frame in 0..1500 {
                let time = frame as f64 / 60.0;
                if frame % 500 == 100 {
                    scene.set_windows(
                        &[window(200.0 + frame as f32 / 5.0)],
                        &[1],
                        Decor::default(),
                        0.0,
                        &config,
                    );
                    scene.piles.iter_mut().for_each(|pile| pile.bins.fill(40.0));
                }
                // Sweep through the ground snow every few seconds.
                let x = (frame % 200) as f32 * 8.0 - 100.0;
                let cursor = Cursor {
                    x,
                    y: 700.0,
                    vx: 480.0,
                    vy: 0.0,
                    radius: 80.0,
                };
                scene.step(1.0 / 60.0, time, &config, Some(cursor));
                painter.update_piles(&scene, &config, start + Duration::from_secs_f64(time));
                scene.piles_changed = false;
                let items = painter.arrange(&scene, &config, time, still, &shown, Part::Everything);
                area.reset();
                mark_changes(&mut area, &shown, &items);
                painter.stale(version).for_each(|rect| area.mark(rect));
                area.settle();
                painter.paint(&mut canvas(&mut kept), &items, &area, true);
                painter.paint(&mut canvas(&mut fresh), &items, &everything, true);
                assert!(
                    kept == fresh,
                    "frame {frame}: the partial repaint differs from a full one"
                );
                // Put the last frame where the compositor would redraw. It has to match everywhere else.
                for rect in area.rects() {
                    covered += rect.area();
                    for y in rect.y0..rect.y1 {
                        let row = (y * SIZE.0) as usize;
                        let span = row + rect.x0 as usize..row + rect.x1 as usize;
                        last[span.clone()].copy_from_slice(&fresh[span]);
                    }
                }
                assert!(
                    last == fresh,
                    "frame {frame}: something changed outside the reported damage"
                );
                shown = items;
                version = painter.version();
            }
            let share = covered as f64 / 1500.0 / count as f64 * 100.0;
            println!(
                "bands {band}:{gap}, still {still:?}: {share:.1} % of the screen per frame, always correct"
            );
            assert!(share < 60.0, "the damage is not partial at all");
        }
    }
}
