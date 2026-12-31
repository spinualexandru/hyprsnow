//! Prototype: the overlay as a plain Wayland client, without iced and without a graphics context.
//!
//! It runs the real simulation, repaints only what the snow touches and tells the compositor so.
//! Takes the same flags as hyprsnow, plus a few environment variables:
//!
//! - `SNOW_BACKEND`: `shm` (software) or `gl`
//! - `SNOW_SURFACE`: `root` draws on the layer surface, `sub` on a subsurface of it. Hyprland takes
//!   every commit of a layer surface as a change of the whole surface, but looks at the reported
//!   damage of a subsurface.
//! - `SNOW_DAMAGE`: `full`, or `HEIGHT:GAP` for bands of that many rows in which spans closer than
//!   the gap are joined
//! - `SNOW_STILL`: how many pixels a flake may move before it is drawn again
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

mod gl;
mod paint;
mod raster;

use clap::Parser;
use paint::Painter;
use paint::{Item, mark_changes};
use raster::{Bands, Canvas, Rect};
use sim::{Cursor, Scene};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_compositor, delegate_layer, delegate_output, delegate_registry, delegate_shm,
    delegate_subcompositor,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    shell::{
        WaylandSurface,
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure,
        },
    },
    shm::{
        Shm, ShmHandler,
        slot::{Buffer, SlotPool},
    },
    subcompositor::SubcompositorState,
};
use wayland_protocols::wp::viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use wayland_client::{
    Connection, Dispatch, EventQueue, QueueHandle,
    globals::registry_queue_init,
    protocol::{wl_output, wl_region, wl_shm, wl_surface},
};

/// Reads `NAME`, or takes the default.
fn setting<T: std::str::FromStr>(name: &str, default: T) -> T {
    match std::env::var(name) {
        Ok(text) => text.parse().unwrap_or_else(|_| panic!("{name}={text} makes no sense")),
        Err(_) => default,
    }
}

struct Client {
    registry: RegistryState,
    outputs: OutputState,
    shm: Shm,
    size: Option<(u32, u32)>,
    closed: bool,
}

/// A buffer and what is drawn in it.
struct Frame {
    buffer: Buffer,
    items: Vec<Item>,
    /// Which version of the piles this buffer shows.
    piles: u64,
}

fn main() {
    let config = config::load(cli::Args::parse());
    let damage = setting("SNOW_DAMAGE", "32:64".to_string());
    let still = setting("SNOW_STILL", 0.75f32);
    hyprland::TRACK_CURSOR.store(config.cursor, Ordering::Relaxed);

    let connection = Connection::connect_to_env().expect("a Wayland compositor");
    let (globals, mut queue): (_, EventQueue<Client>) =
        registry_queue_init(&connection).expect("the registry");
    let handle = queue.handle();
    let compositor = CompositorState::bind(&globals, &handle).expect("wl_compositor");
    let shell = LayerShell::bind(&globals, &handle).expect("the layer shell");
    let mut client = Client {
        registry: RegistryState::new(&globals),
        outputs: OutputState::new(&globals, &handle),
        shm: Shm::bind(&globals, &handle).expect("wl_shm"),
        size: None,
        closed: false,
    };

    let surface = compositor.create_surface(&handle);
    // An empty input region lets every click through.
    let nothing = compositor.wl_compositor().create_region(&handle, ());
    surface.set_input_region(Some(&nothing));
    let layer = shell.create_layer_surface(
        &handle,
        surface,
        Layer::Overlay,
        Some(hyprland::NAMESPACE),
        None,
    );
    layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
    layer.set_exclusive_zone(-1);
    layer.set_keyboard_interactivity(KeyboardInteractivity::None);
    layer.commit();
    while client.size.is_none() {
        queue.blocking_dispatch(&mut client).expect("the first configure");
    }

    let (width, height) = client.size.unwrap();
    let mut pool = SlotPool::new(4096, &client.shm).expect("a buffer pool");

    // What we draw on: the layer surface itself, or a subsurface of it. In the second case the layer
    // surface shows one see-through pixel stretched over the screen, and is never touched again.
    let subsurface = (std::env::var("SNOW_SURFACE").as_deref() != Ok("root")).then(|| {
        let subcompositor =
            SubcompositorState::bind(compositor.wl_compositor().clone(), &globals, &handle)
                .expect("wl_subcompositor");
        let viewporter: WpViewporter = globals.bind(&handle, 1..=1, ()).expect("wp_viewporter");
        let parent = layer.wl_surface();
        let (subsurface, surface) = subcompositor.create_subsurface(parent.clone(), &handle);
        subsurface.set_desync();
        surface.set_input_region(Some(&nothing));
        let viewport = viewporter.get_viewport(parent, &handle, ());
        viewport.set_destination(width as i32, height as i32);
        let (pixel, bytes) = pool.create_buffer(1, 1, 4, wl_shm::Format::Argb8888).expect("a pixel");
        bytes.fill(0);
        pixel.attach_to(parent).expect("attach");
        parent.damage_buffer(0, 0, 1, 1);
        parent.commit();
        (subsurface, surface, viewport, pixel)
    });
    let target = subsurface.as_ref().map_or(layer.wl_surface(), |(_, surface, ..)| surface).clone();
    let mut frames: Vec<Frame> = Vec::new();
    let mut gl = (std::env::var("SNOW_BACKEND").as_deref() == Ok("gl"))
        .then(|| gl::Gl::new(&connection, &target, (width, height), config.color));
    let mut instances: Vec<gl::Instance> = Vec::new();
    let (w, h) = (width as i32, height as i32);
    let mut shown: Vec<Item> = Vec::new();
    let mut shown_piles = 0;
    let bands = damage.split_once(':').map(|(band, gap)| (band.parse().unwrap(), gap.parse().unwrap()));
    let (band, gap) = bands.unwrap_or((32, 64));
    let mut changed = Bands::new(w, h, band, gap);
    // We repaint on a finer grid: here only pixels cost something, not rectangles.
    let mut repaint = Bands::new(w, h, 16, 0);

    let mut scene = Scene::new((0.0, 0.0), width as f32, height as f32, &config, 7);
    let mut painter = Painter::new(&config);
    let mut worlds = hyprland::worlds();
    let mut pointer = Pointer::default();
    let period = Duration::from_secs_f64(1.0 / config.fps.max(1) as f64);
    let (mut last, mut next) = (Instant::now(), Instant::now());
    let mut time = 0.0f64;
    let mut stats = Stats::default();

    while !client.closed {
        // Nothing here needs an answer before the next frame, so sleep right through to it.
        std::thread::sleep(next.saturating_duration_since(Instant::now()));
        let now = Instant::now();
        next = (next + period).max(now);
        queue.flush().expect("a live connection");
        if let Some(guard) = queue.prepare_read() {
            let _ = guard.read();
        }
        queue.dispatch_pending(&mut client).expect("a live connection");

        while let Ok(world) = worlds.try_recv() {
            let Some(monitor) = world.monitors.first() else { continue };
            scene.origin = (monitor.x, monitor.y);
            scene.set_windows(
                &world.windows,
                &world.alive,
                world.decor,
                monitor.reserved_bottom,
                &config,
            );
        }

        let started = Instant::now();
        let dt = now.duration_since(last).as_secs_f32().min(0.05);
        last = now;
        time += dt as f64;
        let cursor = config.cursor.then(|| pointer.update(now)).flatten().map(|(x, y, vx, vy)| {
            Cursor { x, y, vx, vy, radius: config.cursor_radius }
        });
        scene.step(dt, time, &config, cursor);
        let stepped = Instant::now();

        painter.update_piles(&scene, &config, now);
        scene.piles_changed = false;
        let items = painter.arrange(&scene, &config, time, still, &shown);
        changed.reset();
        mark_changes(&mut changed, &shown, &items);
        painter.stale(shown_piles).for_each(|rect| changed.mark(rect));
        changed.settle();
        shown_piles = painter.version();

        let mut index = 0;
        if let Some(gl) = &mut gl {
            instances.clear();
            instances.extend(items.iter().map(gl::Instance::of));
            gl.draw(&painter, &instances);
        } else {
            // The compositor copies shared memory when we commit, so one buffer is nearly always
            // enough.
            let free = frames.iter().position(|frame| pool.canvas(&frame.buffer).is_some());
            index = free.unwrap_or_else(|| {
                let (buffer, canvas) = pool
                    .create_buffer(w, h, w * 4, wl_shm::Format::Argb8888)
                    .expect("a buffer");
                canvas.fill(0);
                frames.push(Frame { buffer, items: Vec::new(), piles: 0 });
                frames.len() - 1
            });
            let frame = &mut frames[index];
            repaint.reset();
            mark_changes(&mut repaint, &frame.items, &items);
            painter.stale(frame.piles).for_each(|rect| repaint.mark(rect));
            repaint.settle();
            let bytes = pool.canvas(&frame.buffer).expect("a free buffer");
            let mut canvas = Canvas { pixels: bytemuck::cast_slice_mut(bytes), width: w, height: h };
            painter.paint(&mut canvas, &items, &repaint);
            frame.items.clone_from(&items);
            frame.piles = painter.version();
        }
        let painted = Instant::now();

        let rects: Vec<Rect> = if bands.is_some() {
            changed.rects().collect()
        } else {
            vec![Rect { x0: 0, y0: 0, x1: w, y1: h }]
        };
        stats.rects += rects.len() as u64;
        stats.area += rects.iter().map(|rect| rect.area() as u64).sum::<u64>();
        stats.items += items.len() as u64;
        stats.moved += items.iter().zip(&shown).filter(|(new, old)| new != old).count() as u64;
        shown = items;

        if let Some(gl) = &gl {
            gl.present(&rects);
        } else {
            for rect in &rects {
                target.damage_buffer(rect.x0, rect.y0, rect.x1 - rect.x0, rect.y1 - rect.y0);
            }
            frames[index].buffer.attach_to(&target).expect("attach");
            target.commit();
        }
        queue.flush().expect("a live connection");

        stats.frames += 1;
        stats.step += stepped - started;
        stats.paint += painted - stepped;
        stats.send += painted.elapsed();
        stats.report(frames.len(), (width * height) as f64);
    }
}

#[derive(Default)]
struct Stats {
    frames: u32,
    rects: u64,
    area: u64,
    items: u64,
    moved: u64,
    step: Duration,
    paint: Duration,
    send: Duration,
}

impl Stats {
    fn report(&mut self, buffers: usize, pixels: f64) {
        if self.frames < 300 {
            return;
        }
        let per = |d: Duration| d.as_secs_f64() * 1e6 / self.frames as f64;
        eprintln!(
            "step {:.0} us, paint {:.0} us, send {:.0} us, {} of {} sprites drawn, {} rects, {:.2} % of the screen, {buffers} buffers",
            per(self.step),
            per(self.paint),
            per(self.send),
            self.moved / self.frames as u64,
            self.items / self.frames as u64,
            self.rects / self.frames as u64,
            self.area as f64 / self.frames as f64 / pixels * 100.0,
        );
        *self = Self::default();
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
        Some((self.position.0, self.position.1, self.velocity.0, self.velocity.1))
    }
}

impl CompositorHandler for Client {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: i32) {}
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {}
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
}

impl OutputHandler for Client {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl LayerShellHandler for Client {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface) {
        self.closed = true;
    }
    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface, configure: LayerSurfaceConfigure, _: u32) {
        self.size = Some(configure.new_size);
    }
}

impl ShmHandler for Client {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for Client {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState];
}

macro_rules! ignore_events {
    ($($interface:ty),*) => {$(
        impl Dispatch<$interface, ()> for Client {
            fn event(_: &mut Self, _: &$interface, _: <$interface as wayland_client::Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
        }
    )*};
}
ignore_events!(wl_region::WlRegion, WpViewporter, WpViewport);

delegate_compositor!(Client);
delegate_subcompositor!(Client);
delegate_output!(Client);
delegate_layer!(Client);
delegate_shm!(Client);
delegate_registry!(Client);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::SnowConfig;
    use crate::sim::{Decor, WindowRect};

    const SIZE: (i32, i32) = (1280, 720);

    fn canvas(pixels: &mut [u32]) -> Canvas<'_> {
        Canvas { pixels, width: SIZE.0, height: SIZE.1 }
    }

    /// Partial repaints must leave nothing behind and must not hide anything from the compositor.
    #[test]
    fn partial_repaints_match_full_ones() {
        let config = SnowConfig { intensity: 6, pile_height: 60.0, gusts: 2.0, ..SnowConfig::default() };
        for (band, gap, still) in [(32, 64, 0.75), (16, 0, 0.0), (48, 200, 1.5)] {
            let mut scene = Scene::new((0.0, 0.0), SIZE.0 as f32, SIZE.1 as f32, &config, 7);
            let window = |x: f32| WindowRect {
                id: 1, x, y: 300.0, w: 600.0, h: 300.0, rank: 0, floating: false, focus: 0,
            };
            let mut painter = Painter::new(&config);
            let mut everything = Bands::new(SIZE.0, SIZE.1, band, gap);
            everything.mark(Rect { x0: 0, y0: 0, x1: SIZE.0, y1: SIZE.1 });
            everything.settle();
            let mut area = Bands::new(SIZE.0, SIZE.1, band, gap);
            let count = (SIZE.0 * SIZE.1) as usize;
            let (mut kept, mut fresh, mut last) = (vec![0u32; count], vec![0u32; count], vec![0u32; count]);
            let mut shown = Vec::new();
            let mut version = 0;
            let start = Instant::now();
            let mut covered = 0i64;
            for frame in 0..1500 {
                let time = frame as f64 / 60.0;
                if frame % 500 == 100 {
                    scene.set_windows(&[window(200.0 + frame as f32 / 5.0)], &[1], Decor::default(), 0.0, &config);
                    scene.piles.iter_mut().for_each(|pile| pile.bins.fill(40.0));
                }
                // Sweep through the ground snow every few seconds.
                let x = (frame % 200) as f32 * 8.0 - 100.0;
                let cursor = Cursor { x, y: 700.0, vx: 480.0, vy: 0.0, radius: 80.0 };
                scene.step(1.0 / 60.0, time, &config, Some(cursor));
                painter.update_piles(&scene, &config, start + Duration::from_secs_f64(time));
                scene.piles_changed = false;
                let items = painter.arrange(&scene, &config, time, still, &shown);
                area.reset();
                mark_changes(&mut area, &shown, &items);
                painter.stale(version).for_each(|rect| area.mark(rect));
                area.settle();
                painter.paint(&mut canvas(&mut kept), &items, &area);
                painter.paint(&mut canvas(&mut fresh), &items, &everything);
                assert!(kept == fresh, "frame {frame}: the partial repaint differs from a full one");
                // Put the last frame where the compositor would redraw. It has to match everywhere else.
                for rect in area.rects() {
                    covered += rect.area();
                    for y in rect.y0..rect.y1 {
                        let row = (y * SIZE.0) as usize;
                        let span = row + rect.x0 as usize..row + rect.x1 as usize;
                        last[span.clone()].copy_from_slice(&fresh[span]);
                    }
                }
                assert!(last == fresh, "frame {frame}: something changed outside the reported damage");
                shown = items;
                version = painter.version();
            }
            let share = covered as f64 / 1500.0 / count as f64 * 100.0;
            println!("bands {band}:{gap}, still {still}: {share:.1} % of the screen per frame, always correct");
            assert!(share < 60.0, "the damage is not partial at all");
        }
    }
}
