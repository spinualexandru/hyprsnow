//! The iced application: one transparent layer surface per monitor, each showing a [`Scene`].

use crate::config::{self, SnowConfig, SnowLayer};
use crate::hyprland::{self, MonitorInfo, World};
use crate::render::SnowCanvas;
use crate::sim::{Cursor, Scene};
use crate::sprites::Sprites;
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
    id: window::Id,
    scene: Scene,
    scale: f32,
    piles: canvas::Cache,
    piles_drawn: Instant,
    /// The compositor has set the surface up, so Hyprland lists it.
    opened: bool,
    reopened: u8,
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
    sprites: Sprites,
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
        sprites: Sprites::new(&config),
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

    fn surface_settings(&self, monitor: &MonitorInfo) -> NewLayerShellSettings {
        NewLayerShellSettings {
            size: Some((0, 0)),
            layer: match self.config.layer {
                SnowLayer::Background => Layer::Background,
                SnowLayer::Bottom => Layer::Bottom,
                SnowLayer::Top => Layer::Top,
                SnowLayer::Overlay => Layer::Overlay,
            },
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

    /// Opens a surface for every monitor that lacks one, closes the ones whose monitor is gone,
    /// and hands each scene its windows.
    fn sync_outputs(&mut self) -> Task<Message> {
        let mut tasks = Vec::new();
        let monitors: Vec<MonitorInfo> = self
            .world
            .monitors
            .iter()
            .filter(|monitor| self.wants(monitor))
            .cloned()
            .collect();

        self.outputs.retain(|output| {
            let keep = monitors.iter().any(|monitor| monitor.name == output.name);
            if !keep {
                tasks.push(Task::done(Message::RemoveWindow(output.id)));
            }
            keep
        });

        for monitor in &monitors {
            let index = match self
                .outputs
                .iter()
                .position(|output| output.name == monitor.name)
            {
                Some(index) => index,
                None => {
                    let id = window::Id::unique();
                    self.seed = self.seed.wrapping_add(0x9e37_79b9);
                    self.outputs.push(Output {
                        name: monitor.name.clone(),
                        id,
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
                        opened: false,
                        reopened: 0,
                    });
                    let settings = self.surface_settings(monitor);
                    tasks.push(Task::done(Message::NewLayerShell { settings, id }));
                    self.outputs.len() - 1
                }
            };

            let output = &mut self.outputs[index];
            output.scale = monitor.scale;
            output.scene.origin = (monitor.x, monitor.y);
            output
                .scene
                .set_shown(self.config.show_on_fullscreen || !monitor.fullscreen);
            output.scene.set_windows(
                &self.world.windows,
                &self.world.alive,
                self.world.decor,
                monitor.reserved_bottom,
                &self.config,
            );
        }

        tasks.push(self.reopen_misplaced());
        Task::batch(tasks)
    }

    /// Moves surfaces that opened on the wrong monitor.
    ///
    /// A surface is asked for by output name, and the layer shell library resolves the name
    /// from what the compositor has told it so far. For a monitor plugged in a moment ago that
    /// can be nothing yet, and then the compositor puts the surface on the focused monitor.
    /// Hyprland lists where our surfaces really are, so this notices and asks again.
    fn reopen_misplaced(&mut self) -> Task<Message> {
        let owned = |name: &str| self.outputs.iter().filter(|o| o.name == name).count();
        let stray = self
            .world
            .monitors
            .iter()
            .any(|monitor| monitor.surfaces as usize > owned(&monitor.name));
        if !stray {
            return Task::none();
        }

        let mut tasks = Vec::new();
        for index in 0..self.outputs.len() {
            let output = &self.outputs[index];
            let Some(monitor) = self
                .world
                .monitors
                .iter()
                .find(|monitor| monitor.name == output.name)
            else {
                continue;
            };
            if !output.opened || monitor.surfaces > 0 {
                continue;
            }
            if output.reopened >= REOPEN_ATTEMPTS {
                continue;
            }
            let settings = self.surface_settings(monitor);
            let output = &mut self.outputs[index];
            let id = window::Id::unique();
            tasks.push(Task::done(Message::RemoveWindow(output.id)));
            tasks.push(Task::done(Message::NewLayerShell { settings, id }));
            output.id = id;
            output.opened = false;
            output.reopened += 1;
            output.piles.clear();
            if output.reopened == REOPEN_ATTEMPTS {
                eprintln!(
                    "hyprsnow: The snow for {} keeps opening on another monitor",
                    output.name
                );
            }
        }
        Task::batch(tasks)
    }

    fn apply_config(&mut self, config: SnowConfig) -> Task<Message> {
        let old = std::mem::replace(&mut self.config, config);
        hyprland::TRACK_CURSOR.store(self.config.cursor, Ordering::Relaxed);

        if old.color != self.config.color || old.image_paths != self.config.image_paths {
            self.sprites = Sprites::new(&self.config);
        }

        let mut tasks = Vec::new();
        if old.layer != self.config.layer {
            // A surface cannot change layer in place here, so open fresh ones.
            for output in self.outputs.drain(..) {
                tasks.push(Task::done(Message::RemoveWindow(output.id)));
            }
        }
        for output in &mut self.outputs {
            output.scene.apply_config(&old, &self.config);
        }
        tasks.push(self.sync_outputs());
        Task::batch(tasks)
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
            app.sync_outputs()
        }
        Message::Config(config) => app.apply_config(*config),
        Message::Opened(id, size) => {
            if let Some(output) = app.outputs.iter_mut().find(|output| output.id == id) {
                output.opened = true;
                output.scene.resize(size.width, size.height, &app.config);
                output.piles.clear();
            }
            // The world we already have may show that it opened in the wrong place.
            app.reopen_misplaced()
        }
        Message::Resized(id, size) => {
            // The compositor has the last word on how big the surface is.
            if let Some(output) = app.outputs.iter_mut().find(|output| output.id == id) {
                output.scene.resize(size.width, size.height, &app.config);
                output.piles.clear();
            }
            Task::none()
        }
        Message::Closed(id) => {
            // The monitor was unplugged. If it is still listed, the next world update reopens it.
            app.outputs.retain(|output| output.id != id);
            Task::none()
        }
        _ => Task::none(),
    }
}

pub fn view(app: &App, id: window::Id) -> Element<'_, Message, Theme, Renderer> {
    match app.outputs.iter().find(|output| output.id == id) {
        Some(output) => Canvas::new(SnowCanvas {
            scene: &output.scene,
            sprites: &app.sprites,
            piles: &output.piles,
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
