//! The surfaces that the snow is drawn on, and what the compositor has to say about them.

use crate::paint::{Item, Painter, Part, mark_changes};
use crate::raster::{Bands, Canvas, Rect};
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
use std::os::fd::AsRawFd;
use std::time::{Duration, Instant};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle,
    globals::registry_queue_init,
    protocol::{
        wl_output::{self, WlOutput},
        wl_region::WlRegion,
        wl_seat::WlSeat,
        wl_shm,
        wl_subsurface::WlSubsurface,
        wl_surface::WlSurface,
    },
};
use wayland_protocols::{
    ext::idle_notify::v1::client::{
        ext_idle_notification_v1::{self, ExtIdleNotificationV1},
        ext_idle_notifier_v1::ExtIdleNotifierV1,
    },
    wp::{
        fractional_scale::v1::client::{
            wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
            wp_fractional_scale_v1::{self, WpFractionalScaleV1},
        },
        viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
    },
};

/// Something the compositor told us. The surface is the layer surface or the one we draw on.
pub enum News {
    /// The size in logical pixels.
    Size(WlSurface, (u32, u32)),
    /// Device pixels for each logical pixel.
    Scale(WlSurface, f32),
    /// The last picture is on screen, and it is a good time for the next one.
    Ready(WlSurface),
    Closed(WlSurface),
    /// Nobody has touched the mouse or the keyboard for a while, or somebody just did.
    Idle(bool),
}

pub struct Wayland {
    registry: RegistryState,
    outputs: OutputState,
    shm: Shm,
    compositor: CompositorState,
    shell: LayerShell,
    subcompositor: SubcompositorState,
    viewporter: WpViewporter,
    scaler: Option<WpFractionalScaleManagerV1>,
    handle: QueueHandle<Self>,
    pub news: Vec<News>,
}

impl Wayland {
    /// `idle_after` asks for news about a user who has gone away.
    pub fn connect(idle_after: Option<Duration>) -> (Self, EventQueue<Self>) {
        let connection = Connection::connect_to_env().expect("a Wayland compositor");
        let (globals, mut queue) = registry_queue_init(&connection).expect("the registry");
        let handle: QueueHandle<Self> = queue.handle();
        let compositor = CompositorState::bind(&globals, &handle).expect("wl_compositor");
        let mut wayland = Self {
            registry: RegistryState::new(&globals),
            outputs: OutputState::new(&globals, &handle),
            shm: Shm::bind(&globals, &handle).expect("wl_shm"),
            shell: LayerShell::bind(&globals, &handle).expect("the layer shell"),
            subcompositor: SubcompositorState::bind(
                compositor.wl_compositor().clone(),
                &globals,
                &handle,
            )
            .expect("wl_subcompositor"),
            viewporter: globals.bind(&handle, 1..=1, ()).expect("wp_viewporter"),
            scaler: globals.bind(&handle, 1..=1, ()).ok(),
            compositor,
            handle: handle.clone(),
            news: Vec::new(),
        };
        if let Some(after) = idle_after {
            let notifier: ExtIdleNotifierV1 = globals
                .bind(&handle, 1..=1, ())
                .expect("ext_idle_notifier_v1");
            let seat: WlSeat = globals.bind(&handle, 1..=1, ()).expect("a seat");
            notifier.get_idle_notification(after.as_millis() as u32, &seat, &handle, ());
        }
        // Learn the names of the outputs.
        queue.roundtrip(&mut wayland).expect("a live connection");
        queue.roundtrip(&mut wayland).expect("a live connection");
        (wayland, queue)
    }

    pub fn output(&self, name: &str) -> Option<WlOutput> {
        self.outputs.outputs().find(|output| {
            self.outputs
                .info(output)
                .is_some_and(|info| info.name.as_deref() == Some(name))
        })
    }

    /// Takes in what the compositor sent. If that is nothing, waits for it for at most `patience`.
    pub fn listen(&mut self, queue: &mut EventQueue<Self>, patience: Duration) {
        queue.flush().expect("a live connection");
        if let Some(guard) = queue.prepare_read() {
            let descriptor = guard.connection_fd().as_raw_fd();
            let mut wait = libc::pollfd {
                fd: descriptor,
                events: libc::POLLIN,
                revents: 0,
            };
            // Safety: one valid pollfd, and the guard keeps its descriptor open.
            if unsafe { libc::poll(&mut wait, 1, patience.as_millis() as i32) } > 0 {
                let _ = guard.read();
            }
        }
        queue.dispatch_pending(self).expect("a live connection");
    }
}

/// A buffer and what is drawn in it.
struct Frame {
    buffer: Buffer,
    items: Vec<Item>,
    /// Which version of the piles this buffer shows.
    piles: u64,
}

/// How to tell the compositor what changed.
#[derive(Clone, Copy)]
pub struct Tuning {
    /// Height of the bands that damage is reported in, and which gaps between spans to close. Nothing
    /// reports the whole surface every time.
    pub bands: Option<(i32, i32)>,
    /// How many pixels a flake may move before it is drawn again.
    pub still: f32,
}

/// The snow on one layer of one monitor.
///
/// Hyprland takes every commit of a layer surface as a change of the whole surface, but looks at the
/// reported damage of a subsurface. So the layer surface shows a single see-through pixel, stretched
/// over the monitor and never touched again, and the snow is on a subsurface of it.
pub struct Pane {
    pub layer: Layer,
    pub part: Part,
    parent: LayerSurface,
    parent_viewport: WpViewport,
    subsurface: WlSubsurface,
    surface: WlSurface,
    viewport: WpViewport,
    fraction: Option<WpFractionalScaleV1>,
    handle: QueueHandle<Wayland>,
    pool: SlotPool,
    pixel: Option<Buffer>,
    /// In logical pixels.
    pub size: Option<(u32, u32)>,
    pub scale: f32,
    /// The compositor has not shown the last picture yet.
    pub waiting: bool,
    canvas: Option<Contents>,
}

/// Everything that depends on the size in device pixels.
struct Contents {
    size: (i32, i32),
    frames: Vec<Frame>,
    /// What is on screen.
    shown: Vec<Item>,
    shown_piles: u64,
    changed: Bands,
    /// We repaint on a finer grid: here only pixels cost something, not rectangles.
    repaint: Bands,
}

impl Pane {
    pub fn open(
        wayland: &Wayland,
        namespace: &str,
        output: Option<&WlOutput>,
        layer: Layer,
        part: Part,
        scale: f32,
    ) -> Self {
        let handle = &wayland.handle;
        // An empty input region lets every click through.
        let nothing = wayland.compositor.wl_compositor().create_region(handle, ());
        let surface = wayland.compositor.create_surface(handle);
        surface.set_input_region(Some(&nothing));
        let parent =
            wayland
                .shell
                .create_layer_surface(handle, surface, layer, Some(namespace), output);
        parent.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
        // Stretches over bars and panels instead of stopping at them.
        parent.set_exclusive_zone(-1);
        parent.set_keyboard_interactivity(KeyboardInteractivity::None);
        let below = parent.wl_surface();
        let (subsurface, surface) = wayland
            .subcompositor
            .create_subsurface(below.clone(), handle);
        subsurface.set_desync();
        surface.set_input_region(Some(&nothing));
        nothing.destroy();
        let viewport_of =
            |surface: &WlSurface| wayland.viewporter.get_viewport(surface, handle, ());
        let fraction = wayland
            .scaler
            .as_ref()
            .map(|scaler| scaler.get_fractional_scale(below, handle, below.clone()));
        let pane = Self {
            layer,
            part,
            parent_viewport: viewport_of(below),
            viewport: viewport_of(&surface),
            subsurface,
            surface,
            fraction,
            handle: handle.clone(),
            pool: SlotPool::new(4096, &wayland.shm).expect("shared memory"),
            pixel: None,
            size: None,
            scale,
            waiting: false,
            canvas: None,
            parent,
        };
        pane.parent.commit();
        pane
    }

    pub fn owns(&self, surface: &WlSurface) -> bool {
        self.parent.wl_surface() == surface || self.surface == *surface
    }

    pub fn resize(&mut self, size: (u32, u32), scale: f32) {
        (self.size, self.scale) = (Some(size), scale);
        self.canvas = None;
        let (width, height) = (size.0 as i32, size.1 as i32);
        let below = self.parent.wl_surface();
        if self.pixel.is_none() {
            let format = wl_shm::Format::Argb8888;
            let (pixel, bytes) = self.pool.create_buffer(1, 1, 4, format).expect("a pixel");
            bytes.fill(0);
            pixel.attach_to(below).expect("a fresh buffer");
            below.damage_buffer(0, 0, 1, 1);
            self.pixel = Some(pixel);
        }
        self.parent_viewport.set_destination(width, height);
        self.viewport.set_destination(width, height);
        below.commit();
    }

    /// What is on screen now, so that flakes that hardly moved can stay as they are.
    pub fn shown(&self) -> &[Item] {
        self.canvas.as_ref().map_or(&[], |canvas| &canvas.shown)
    }

    /// Draws what changed and hands it to the compositor.
    pub fn show(&mut self, painter: &Painter, items: Vec<Item>, tuning: Tuning, stats: &mut Stats) {
        let Some((width, height)) = self.size else {
            return;
        };
        let began = Instant::now();
        let device = |logical: u32| (logical as f32 * self.scale).round() as i32;
        let (w, h) = (device(width), device(height));
        let (band, gap) = tuning.bands.unwrap_or((h, w));
        let canvas = self.canvas.get_or_insert_with(|| Contents {
            size: (w, h),
            frames: Vec::new(),
            shown: Vec::new(),
            shown_piles: 0,
            changed: Bands::new(w, h, band, gap),
            repaint: Bands::new(w, h, 16, 0),
        });
        let piles = self.part != Part::Distant;

        canvas.changed.reset();
        mark_changes(&mut canvas.changed, &canvas.shown, &items);
        if piles {
            painter
                .stale(canvas.shown_piles)
                .for_each(|rect| canvas.changed.mark(rect));
        }
        canvas.changed.settle();
        let first = canvas.frames.is_empty();
        let whole = Rect {
            x0: 0,
            y0: 0,
            x1: w,
            y1: h,
        };
        let rects: Vec<Rect> = if first || tuning.bands.is_none() {
            vec![whole]
        } else {
            canvas.changed.rects().collect()
        };
        if rects.is_empty() {
            return;
        }

        // The compositor copies shared memory when we commit, so one buffer is nearly always enough.
        let free = canvas
            .frames
            .iter()
            .position(|frame| self.pool.canvas(&frame.buffer).is_some());
        let index = free.unwrap_or_else(|| {
            let format = wl_shm::Format::Argb8888;
            let (buffer, bytes) = self
                .pool
                .create_buffer(w, h, w * 4, format)
                .expect("a buffer");
            bytes.fill(0);
            canvas.frames.push(Frame {
                buffer,
                items: Vec::new(),
                piles: 0,
            });
            canvas.frames.len() - 1
        });
        let frame = &mut canvas.frames[index];
        canvas.repaint.reset();
        mark_changes(&mut canvas.repaint, &frame.items, &items);
        if piles {
            painter
                .stale(frame.piles)
                .for_each(|rect| canvas.repaint.mark(rect));
        }
        canvas.repaint.settle();
        let bytes = self.pool.canvas(&frame.buffer).expect("a free buffer");
        let mut pixels = Canvas {
            pixels: bytemuck::cast_slice_mut(bytes),
            width: w,
            height: h,
        };
        painter.paint(&mut pixels, &items, &canvas.repaint, piles);
        frame.items.clone_from(&items);
        frame.piles = painter.version();
        let painted = Instant::now();

        for rect in &rects {
            self.surface
                .damage_buffer(rect.x0, rect.y0, rect.x1 - rect.x0, rect.y1 - rect.y0);
        }
        frame
            .buffer
            .attach_to(&self.surface)
            .expect("a free buffer");
        self.surface.frame(&self.handle, self.surface.clone());
        self.surface.commit();
        self.waiting = true;

        stats.panes += 1;
        stats.rects += rects.len() as u64;
        stats.share +=
            rects.iter().map(|rect| rect.area()).sum::<i64>() as f64 / whole.area() as f64;
        stats.items += items.len() as u64;
        stats.moved += items
            .iter()
            .zip(&canvas.shown)
            .filter(|(new, old)| new != old)
            .count() as u64;
        stats.buffers = canvas.frames.len();
        stats.paint += painted - began;
        stats.send += painted.elapsed();
        canvas.shown = items;
        canvas.shown_piles = painter.version();
    }
}

impl Drop for Pane {
    fn drop(&mut self) {
        // The layer surface takes care of itself.
        if let Some(fraction) = &self.fraction {
            fraction.destroy();
        }
        self.viewport.destroy();
        self.parent_viewport.destroy();
        self.subsurface.destroy();
        self.surface.destroy();
    }
}

/// Averages over a few seconds, printed to stderr.
#[derive(Default)]
pub struct Stats {
    pub frames: u32,
    panes: u32,
    rects: u64,
    share: f64,
    items: u64,
    moved: u64,
    buffers: usize,
    pub step: Duration,
    paint: Duration,
    send: Duration,
}

impl Stats {
    pub fn report(&mut self) {
        if self.frames < 300 {
            return;
        }
        let per = |d: Duration| d.as_secs_f64() * 1e6 / self.frames as f64;
        let panes = self.panes.max(1) as u64;
        eprintln!(
            "step {:.0} us, paint {:.0} us, send {:.0} us, {} of {} sprites drawn, {} rects, {:.2} % of the screen, {} buffers",
            per(self.step),
            per(self.paint),
            per(self.send),
            self.moved / panes,
            self.items / panes,
            self.rects / panes,
            self.share / panes as f64 * 100.0,
            self.buffers,
        );
        *self = Self::default();
    }
}

impl CompositorHandler for Wayland {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &WlSurface,
        factor: i32,
    ) {
        // Only for compositors that cannot be more precise.
        if self.scaler.is_none() {
            self.news.push(News::Scale(surface.clone(), factor as f32));
        }
    }
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, surface: &WlSurface, _: u32) {
        self.news.push(News::Ready(surface.clone()));
    }
    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: wl_output::Transform,
    ) {
    }
    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: &WlOutput,
    ) {
    }
    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: &WlOutput,
    ) {
    }
}

impl OutputHandler for Wayland {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }
    // Hyprland reports monitors as well, and with more detail.
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}
}

impl LayerShellHandler for Wayland {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        self.news.push(News::Closed(layer.wl_surface().clone()));
    }
    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _: u32,
    ) {
        self.news
            .push(News::Size(layer.wl_surface().clone(), configure.new_size));
    }
}

impl ShmHandler for Wayland {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for Wayland {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState];
}

impl Dispatch<WpFractionalScaleV1, WlSurface> for Wayland {
    fn event(
        state: &mut Self,
        _: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        surface: &WlSurface,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            state
                .news
                .push(News::Scale(surface.clone(), scale as f32 / 120.0));
        }
    }
}

impl Dispatch<ExtIdleNotificationV1, ()> for Wayland {
    fn event(
        state: &mut Self,
        _: &ExtIdleNotificationV1,
        event: ext_idle_notification_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        state.news.push(News::Idle(matches!(
            event,
            ext_idle_notification_v1::Event::Idled
        )));
    }
}

macro_rules! ignore_events {
    ($($interface:ty),*) => {$(
        impl Dispatch<$interface, ()> for Wayland {
            fn event(
                _: &mut Self,
                _: &$interface,
                _: <$interface as Proxy>::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
            }
        }
    )*};
}
ignore_events!(
    WlRegion,
    WlSeat,
    WpViewporter,
    WpViewport,
    WpFractionalScaleManagerV1,
    ExtIdleNotifierV1
);

delegate_compositor!(Wayland);
delegate_subcompositor!(Wayland);
delegate_output!(Wayland);
delegate_layer!(Wayland);
delegate_shm!(Wayland);
delegate_registry!(Wayland);
