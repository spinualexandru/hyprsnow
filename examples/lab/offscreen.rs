//! Renders a scene into memory with the same renderer settings the app runs with.

use crate::config::SnowConfig;
use crate::render::SnowCanvas;
use crate::sim::Scene;
use crate::sprites::Sprites;
use iced::advanced::Renderer as _;
use iced::advanced::renderer::Headless as _;
use iced::widget::canvas::{self, Program};
use iced::{Color, Font, Pixels, Rectangle, Renderer, Size, Theme, mouse};
use iced_graphics::geometry::Renderer as _;
use iced_wgpu::wgpu;

/// The app runs with `antialiasing: false`, but iced's own headless renderer turns 4x MSAA on.
/// Building the engine by hand keeps the reproduction honest.
pub fn wgpu_renderer(antialiasing: Option<iced_graphics::Antialiasing>) -> Renderer {
    let (adapter, device, queue) = device();
    let engine = iced_wgpu::Engine::new(
        &adapter,
        device,
        queue,
        wgpu::TextureFormat::Rgba8Unorm,
        antialiasing,
        iced_graphics::Shell::headless(),
    );
    Renderer::Primary(iced_wgpu::Renderer::new(
        engine,
        Font::DEFAULT,
        Pixels(16.0),
    ))
}

pub fn device() -> (wgpu::Adapter, wgpu::Device, wgpu::Queue) {
    iced::futures::executor::block_on(async {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::from_env()
                    .unwrap_or(wgpu::PowerPreference::LowPower),
                force_fallback_adapter: false,
                compatible_surface: None,
            })
            .await
            .expect("a graphics adapter");
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                required_limits: wgpu::Limits {
                    max_bind_groups: 2,
                    ..wgpu::Limits::default()
                },
                ..Default::default()
            })
            .await
            .expect("a graphics device");
        eprintln!("adapter: {}", adapter.get_info().name);
        (adapter, device, queue)
    })
}

pub fn software_renderer() -> Renderer {
    iced::futures::executor::block_on(Renderer::new(
        Font::DEFAULT,
        Pixels(16.0),
        Some("tiny-skia"),
    ))
    .expect("the software renderer")
}

pub struct Shot {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Shot {
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let at = ((y * self.width + x) * 4) as usize;
        self.rgba[at..at + 4].try_into().unwrap()
    }

    pub fn luma(&self, x: u32, y: u32) -> f32 {
        let [r, g, b, _] = self.pixel(x, y);
        0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32
    }

    /// A crop, enlarged by a whole factor so single pixels can be seen.
    pub fn crop(&self, x: u32, y: u32, width: u32, height: u32, zoom: u32) -> Shot {
        let mut rgba = Vec::with_capacity((width * height * zoom * zoom * 4) as usize);
        for py in 0..height * zoom {
            for px in 0..width * zoom {
                let sx = (x + px / zoom).min(self.width - 1);
                let sy = (y + py / zoom).min(self.height - 1);
                rgba.extend_from_slice(&self.pixel(sx, sy));
            }
        }
        Shot {
            width: width * zoom,
            height: height * zoom,
            rgba,
        }
    }

    pub fn save(&self, path: &str) {
        let file = std::io::BufWriter::new(std::fs::File::create(path).expect("create the image"));
        let mut encoder = png::Encoder::new(file, self.width, self.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().expect("write the header");
        writer
            .write_image_data(&self.rgba)
            .expect("write the image");
    }
}

pub fn draw(
    renderer: &mut Renderer,
    scene: &Scene,
    sprites: &Sprites,
    cfg: &SnowConfig,
    time: f64,
    scale: f32,
    background: Color,
) -> Shot {
    let bounds = Rectangle::with_size(Size::new(scene.width, scene.height));
    let physical = Size::new(
        (scene.width * scale).round() as u32,
        (scene.height * scale).round() as u32,
    );
    let cache = canvas::Cache::new();
    let snow = SnowCanvas {
        scene,
        sprites,
        piles: Some(&cache),
        config: cfg,
        time,
        scale,
    };
    renderer.reset(bounds);
    let geometry = Program::<()>::draw(
        &snow,
        &(),
        renderer,
        &Theme::Dark,
        bounds,
        mouse::Cursor::Unavailable,
    );
    for layer in geometry {
        renderer.draw_geometry(layer);
    }
    let rgba = renderer.screenshot(physical, scale, background);
    Shot {
        width: physical.width,
        height: physical.height,
        rgba,
    }
}
