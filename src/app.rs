//! The iced application: one [`Scene`] per monitor, drawn across its transparent layer surfaces.

use crate::config::{self, SnowConfig, SnowLayer};
use crate::hyprland::{self, MonitorInfo, World};
use crate::render::{Handles, SnowCanvas};
use crate::sim::{Cursor, Scene};
use iced::futures::StreamExt;
use iced::widget::canvas::{self, Canvas};
use iced::widget::space;
use iced::{Element, Event, Length, Renderer, Size, Subscription, Task, Theme, window};
use iced_layershell::reexport::{
    Anchor, KeyboardInteractivity, Layer, NewLayerShellSettings, OutputOption,
};
use iced_layershell::to_layer_message;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

/// Longest step the simulation takes at once. Keeps a stall from flinging flakes around.
const MAX_STEP: f32 = 0.05;
/// How often the slowly changing snow piles are redrawn, at most.
const PILE_REDRAW: Duration = Duration::from_millis(250);
/// Pointer samples further apart than this say nothing about how fast the pointer is moving:
/// it was not being followed in between. A resting pointer is sampled every 200 ms.
const POINTER_GAP: Duration = Duration::from_millis(500);
/// How often a surface that opened on the wrong monitor is opened again before giving up.
const REOPEN_ATTEMPTS: u8 = 3;

struct Output {
    name: String,
    surfaces: Vec<Surface>,
    scene: Scene,
    scale: f32,
    piles: canvas::Cache,
    piles_drawn: Instant,
}

struct Surface {
    id: window::Id,
    layer: Layer,
    /// The compositor has set the surface up, so Hyprland lists it.
    opened: bool,
    reopened: u8,
}

impl SnowLayer {
    fn surfaces(self) -> &'static [Layer] {
        match self {
            Self::Background => &[Layer::Background],
            Self::Bottom => &[Layer::Bottom],
            Self::Top => &[Layer::Top],
            Self::Overlay => &[Layer::Overlay],
            Self::Both => &[Layer::Bottom, Layer::Overlay],
        }
    }

    fn draws_piles(self, layer: Layer) -> bool {
        self != Self::Both || layer != Layer::Bottom
    }
}

/// Turns pointer samples, which arrive slower than frames, into a position and a velocity.
#[derive(Default)]
struct Pointer {
    sample: u32,
    position: (f32, f32),
    velocity: (f32, f32),
    seen: Option<Instant>,
}

impl Pointer {
    fn update(&mut self, now: Instant) -> Option<(f32, f32, f32, f32)> {
        self.feed(now, hyprland::cursor()?)
    }

    /// Takes the latest sample, which may be one it has already seen.
    fn feed(
        &mut self,
        now: Instant,
        (sample, x, y): (u32, f32, f32),
    ) -> Option<(f32, f32, f32, f32)> {
        if sample != self.sample {
            let gap = self.seen.map(|seen| now.duration_since(seen));
            self.velocity = match gap {
                Some(gap) if gap <= POINTER_GAP => {
                    let elapsed = gap.as_secs_f32().max(0.005);
                    let fresh = (
                        (x - self.position.0) / elapsed,
                        (y - self.position.1) / elapsed,
                    );
                    (
                        self.velocity.0 * 0.4 + fresh.0 * 0.6,
                        self.velocity.1 * 0.4 + fresh.1 * 0.6,
                    )
                }
                // The first sample, or the first after a pause. Wherever the pointer went
                // in the meantime, it did not get there in one sweep.
                _ => (0.0, 0.0),
            };
            self.sample = sample;
            self.position = (x, y);
            self.seen = Some(now);
        } else if self
            .seen
            .is_some_and(|seen| now.duration_since(seen) > Duration::from_millis(600))
        {
            // Samples stopped coming, so we no longer know where the pointer is.
            return None;
        }
        Some((
            self.position.0,
            self.position.1,
            self.velocity.0,
            self.velocity.1,
        ))
    }
}

pub struct App {
    config: SnowConfig,
    sprites: Handles,
    outputs: Vec<Output>,
    world: World,
    pointer: Pointer,
    last_tick: Instant,
    /// Seconds of animation so far. An `f32` would run out of precision within days.
    time: f64,
    seed: u64,
}

#[to_layer_message(multi)]
#[derive(Debug, Clone)]
pub enum Message {
    Tick(Instant),
    World(World),
    Config(Box<SnowConfig>),
    Opened(window::Id, Size),
    Resized(window::Id, Size),
    Closed(window::Id),
}

pub fn boot(config: SnowConfig) -> (App, Task<Message>) {
    hyprland::TRACK_CURSOR.store(config.cursor, Ordering::Relaxed);
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |elapsed| elapsed.as_nanos() as u64);

    let app = App {
        sprites: Handles::new(&config),
        config,
        outputs: Vec::new(),
        world: World::default(),
        pointer: Pointer::default(),
        last_tick: Instant::now(),
        time: 0.0,
        seed,
    };
    (app, Task::none())
}

impl App {
    /// True while any monitor has snow to draw.
    fn animating(&self) -> bool {
        self.outputs.iter().any(|output| output.scene.active())
    }

    fn wants(&self, monitor: &MonitorInfo) -> bool {
        self.config.monitors.is_empty() || self.config.monitors.contains(&monitor.name)
    }

    fn surface_settings(layer: Layer, monitor: &MonitorInfo) -> NewLayerShellSettings {
        NewLayerShellSettings {
            size: Some((0, 0)),
            layer,
            anchor: Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right,
            // -1 stretches over bars and panels instead of stopping at them.
            exclusive_zone: Some(-1),
            margin: None,
            keyboard_interactivity: KeyboardInteractivity::None,
            output_option: if monitor.name.is_empty() {
                OutputOption::Active
            } else {
                OutputOption::OutputName(monitor.name.clone())
            },
            events_transparent: true,
            namespace: Some(hyprland::NAMESPACE.to_string()),
        }
    }

    /// Reconcile monitors and layers independently so the scene survives a layer change.
    fn sync_outputs(&mut self) -> Task<Message> {
        let mut tasks = Vec::new();
        let layers = self.config.layer.surfaces();
        let monitors: Vec<MonitorInfo> = self
            .world
            .monitors
            .iter()
            .filter(|monitor| self.wants(monitor))
            .cloned()
            .collect();

        self.outputs.retain_mut(|output| {
            let keep = monitors.iter().any(|monitor| monitor.name == output.name);
            output.surfaces.retain(|surface| {
                if keep && layers.contains(&surface.layer) {
                    true
                } else {
                    tasks.push(Task::done(Message::RemoveWindow(surface.id)));
                    false
                }
            });
            keep
        });

        for monitor in &monitors {
            let output = match self
                .outputs
                .iter_mut()
                .find(|output| output.name == monitor.name)
            {
                Some(output) => output,
                None => {
                    self.seed = self.seed.wrapping_add(0x9e37_79b9);
                    self.outputs.push(Output {
                        name: monitor.name.clone(),
                        surfaces: Vec::new(),
                        scene: Scene::new(
                            (monitor.x, monitor.y),
                            monitor.width,
                            monitor.height,
                            &self.config,
                            self.seed,
                        ),
                        scale: monitor.scale,
                        piles: canvas::Cache::new(),
                        piles_drawn: Instant::now(),
                    });
                    self.outputs.last_mut().unwrap()
                }
            };

            for &layer in layers {
                if !output.surfaces.iter().any(|surface| surface.layer == layer) {
                    let id = window::Id::unique();
                    let settings = Self::surface_settings(layer, monitor);
                    tasks.push(Task::done(Message::NewLayerShell { settings, id }));
                    output.surfaces.push(Surface {
                        id,
                        layer,
                        opened: false,
                        reopened: 0,
                    });
                }
            }
            output.scale = monitor.scale;
            output.scene.origin = (monitor.x, monitor.y);
            output.scene.set_shown(
                (self.config.show_on_fullscreen || !monitor.fullscreen) && !monitor.dark,
            );
            output.scene.set_windows(
                &self.world.windows,
                &self.world.alive,
                self.world.decor,
                monitor.reserved_bottom,
                &self.config,
            );
        }

        Task::batch(tasks)
    }

    /// Moves surfaces that opened on the wrong monitor.
    ///
    /// A surface is asked for by output name, and the layer shell library resolves the name
    /// from what the compositor has told it so far. For a monitor plugged in a moment ago that
    /// can be nothing yet, and then the compositor puts the surface on the focused monitor.
    /// Hyprland lists where our surfaces really are, so this notices and asks again.
    fn reopen_misplaced(&mut self) -> Task<Message> {
        let mut tasks = Vec::new();
        for &layer in self.config.layer.surfaces() {
            // A missing surface only indicates misplacement if this same layer has a surplus
            // elsewhere. Its sibling may already be on the correct monitor.
            let stray =
                self.world.monitors.iter().any(|monitor| {
                    monitor.surfaces[layer as usize] > usize::from(self.wants(monitor))
                });
            if !stray {
                continue;
            }

            for output in &mut self.outputs {
                let Some(monitor) = self.world.monitors.iter().find(|m| m.name == output.name)
                else {
                    continue;
                };
                if monitor.surfaces[layer as usize] != 0 {
                    continue;
                }
                let Some(surface) = output.surfaces.iter_mut().find(|s| s.layer == layer) else {
                    continue;
                };
                if !surface.opened || surface.reopened >= REOPEN_ATTEMPTS {
                    continue;
                }
                tasks.push(Task::done(Message::RemoveWindow(surface.id)));
                surface.id = window::Id::unique();
                surface.opened = false;
                surface.reopened += 1;
                let settings = Self::surface_settings(layer, monitor);
                tasks.push(Task::done(Message::NewLayerShell {
                    settings,
                    id: surface.id,
                }));
                output.piles.clear();
                if surface.reopened == REOPEN_ATTEMPTS {
                    eprintln!(
                        "hyprsnow: The {layer:?} snow for {} keeps opening on another monitor",
                        output.name
                    );
                }
            }
        }
        Task::batch(tasks)
    }

    fn apply_config(&mut self, config: SnowConfig) -> Task<Message> {
        let old = std::mem::replace(&mut self.config, config);
        hyprland::TRACK_CURSOR.store(self.config.cursor, Ordering::Relaxed);

        if old.color != self.config.color || old.image_paths != self.config.image_paths {
            self.sprites = Handles::new(&self.config);
        }

        for output in &mut self.outputs {
            output.scene.apply_config(&old, &self.config);
            output.piles.clear();
        }
        self.sync_outputs()
    }

    fn surface_size(&mut self, id: window::Id, size: Size, opened: bool) {
        for output in &mut self.outputs {
            if let Some(surface) = output.surfaces.iter_mut().find(|s| s.id == id) {
                if opened {
                    surface.opened = true;
                    hyprland::refresh_surfaces();
                }
                // Both surfaces fill the monitor. Use one size authority so asynchronous
                // configure events cannot resize the shared scene back to an old size.
                if self.config.layer.draws_piles(surface.layer) {
                    output.scene.resize(size.width, size.height, &self.config);
                    output.piles.clear();
                }
                break;
            }
        }
    }

    fn tick(&mut self, now: Instant) {
        let dt = now
            .saturating_duration_since(self.last_tick)
            .as_secs_f32()
            .min(MAX_STEP);
        self.last_tick = now;
        if dt <= 0.0 {
            return;
        }
        self.time += dt as f64;

        let cursor = self
            .config
            .cursor
            .then(|| self.pointer.update(now))
            .flatten()
            .map(|(x, y, vx, vy)| Cursor {
                x,
                y,
                vx,
                vy,
                radius: self.config.cursor_radius,
            });

        for output in &mut self.outputs {
            // Piles fade with the scene and when they come back into view. Both are checked
            // before the step so that the frame which completes a fade is drawn as well.
            let scene = &output.scene;
            let fading = (scene.visibility > 0.0 && scene.visibility < 1.0)
                || scene
                    .piles
                    .iter()
                    .any(|pile| pile.present && pile.reveal < 1.0);
            output.scene.step(dt, self.time, &self.config, cursor);

            let due = now.saturating_duration_since(output.piles_drawn) >= PILE_REDRAW;
            if output.scene.piles_changed || fading || (due && output.scene.piles_drifted()) {
                output.scene.piles_changed = false;
                output.piles.clear();
                output.piles_drawn = now;
            }
        }
    }
}

pub fn update(app: &mut App, message: Message) -> Task<Message> {
    let task = handle(app, message);
    // Any message can show or hide a scene, and the watcher rests while none is showing.
    hyprland::set_animating(app.animating());
    task
}

fn handle(app: &mut App, message: Message) -> Task<Message> {
    match message {
        Message::Tick(now) => {
            app.tick(now);
            Task::none()
        }
        Message::World(world) => {
            app.world = world;
            Task::batch([app.sync_outputs(), app.reopen_misplaced()])
        }
        Message::Config(config) => app.apply_config(*config),
        Message::Opened(id, size) => {
            app.surface_size(id, size, true);
            Task::none()
        }
        Message::Resized(id, size) => {
            app.surface_size(id, size, false);
            Task::none()
        }
        Message::Closed(id) => {
            for output in &mut app.outputs {
                if let Some(index) = output.surfaces.iter().position(|s| s.id == id) {
                    output.surfaces.swap_remove(index);
                    hyprland::refresh_surfaces();
                    break;
                }
            }
            Task::none()
        }
        _ => Task::none(),
    }
}

pub fn view(app: &App, id: window::Id) -> Element<'_, Message, Theme, Renderer> {
    match app.outputs.iter().find_map(|output| {
        let surface = output.surfaces.iter().find(|surface| surface.id == id)?;
        Some((output, surface.layer))
    }) {
        Some((output, layer)) => Canvas::new(SnowCanvas {
            scene: &output.scene,
            sprites: &app.sprites,
            piles: app.config.layer.draws_piles(layer).then_some(&output.piles),
            config: &app.config,
            time: app.time,
            scale: output.scale,
        })
        .width(Length::Fill)
        .height(Length::Fill)
        .into(),
        None => space().into(),
    }
}

fn world_messages() -> impl iced::futures::Stream<Item = Message> {
    hyprland::worlds().map(Message::World)
}

fn config_messages() -> impl iced::futures::Stream<Item = Message> {
    config::changes().map(|config| Message::Config(Box::new(config)))
}

fn window_messages(event: Event, _status: iced::event::Status, id: window::Id) -> Option<Message> {
    match event {
        Event::Window(window::Event::Opened { size, .. }) => Some(Message::Opened(id, size)),
        Event::Window(window::Event::Resized(size)) => Some(Message::Resized(id, size)),
        Event::Window(window::Event::Closed) => Some(Message::Closed(id)),
        _ => None,
    }
}

pub fn subscription(app: &App) -> Subscription<Message> {
    let mut subscriptions = vec![
        Subscription::run(world_messages),
        Subscription::run(config_messages),
        iced::event::listen_with(window_messages),
    ];

    // With every monitor hidden behind a fullscreen window there is nothing to animate, and the
    // process sleeps until Hyprland reports a change.
    if app.animating() {
        subscriptions.push(match app.config.fps {
            0 => window::frames().map(Message::Tick),
            fps => iced::time::every(Duration::from_secs_f64(1.0 / fps as f64)).map(Message::Tick),
        });
    }

    Subscription::batch(subscriptions)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_misplaced_half_of_a_pair_is_reopened() {
        let config = SnowConfig {
            layer: SnowLayer::Both,
            ..SnowConfig::default()
        };
        let (mut app, _) = boot(config);
        let monitor = |name: &str, surfaces| MonitorInfo {
            name: name.into(),
            x: 0.0,
            y: 0.0,
            width: 1920.0,
            height: 1080.0,
            scale: 1.0,
            fullscreen: false,
            dark: false,
            reserved_bottom: 0.0,
            surfaces,
        };
        app.world.monitors = vec![monitor("A", [0, 1, 0, 2]), monitor("B", [0, 1, 0, 0])];
        let _ = app.sync_outputs();
        for output in &mut app.outputs {
            for surface in &mut output.surfaces {
                surface.opened = true;
            }
        }
        let ids = |app: &App| {
            app.outputs
                .iter()
                .flat_map(|output| output.surfaces.iter().map(|surface| surface.id))
                .collect::<Vec<_>>()
        };
        let before = ids(&app);
        let _ = app.reopen_misplaced();
        let after = ids(&app);
        assert_eq!(&after[..3], &before[..3]);
        assert_ne!(after[3], before[3]);
        let _ = handle(&mut app, Message::Closed(before[3]));
        assert_eq!(ids(&app), after);
    }

    #[test]
    fn pointer_speed_follows_steady_samples() {
        let start = Instant::now();
        let mut pointer = Pointer::default();
        let mut speed = 0.0;
        for step in 1..=20u32 {
            let now = start + Duration::from_millis(33) * step;
            let (_, _, vx, _) = pointer.feed(now, (step, step as f32 * 10.0, 0.0)).unwrap();
            speed = vx;
        }
        // 10 px every 33 ms.
        assert!((speed - 303.0).abs() < 5.0, "measured {speed}");
    }

    #[test]
    fn a_jump_during_a_pause_is_not_a_fling() {
        let start = Instant::now();
        let mut pointer = Pointer::default();
        pointer.feed(start, (1, 100.0, 100.0));
        pointer.feed(start + Duration::from_millis(33), (2, 110.0, 100.0));

        // Nobody looked for ten minutes, and the pointer is somewhere else now.
        let later = start + Duration::from_secs(600);
        let (x, _, vx, vy) = pointer.feed(later, (3, 1100.0, 100.0)).unwrap();
        assert_eq!((x, vx, vy), (1100.0, 0.0, 0.0));

        // Resting there, sampled at the idle rate, it stays still.
        let (_, _, vx, _) = pointer
            .feed(later + Duration::from_millis(200), (4, 1100.0, 100.0))
            .unwrap();
        assert_eq!(vx, 0.0);
    }
}
