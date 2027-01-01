//! Looks at the snow without a compositor: draws exactly what the direct client would, on top of a
//! made-up desktop, and saves it.
//!
//! `cargo run --release --example look -- COMMAND OUT.png [hyprsnow options]`
//!
//! - `still`: the scene after `MINUTES` (4), on a dark and on a light desktop
//! - `trails`: many exposures of a few flakes on top of each other, to judge how they move
//! - `dig`: the pointer going through a tall pile, step by step
//! - `sprites`: a close look at some flakes, on a dark and on a light window
//! - `bench`: how long the parts of a frame take
#![allow(dead_code)]

#[path = "../../src/cli.rs"]
mod cli;
#[path = "../../src/config.rs"]
mod config;
#[path = "../direct/lanes.rs"]
mod lanes;
#[path = "../direct/paint.rs"]
mod paint;
#[path = "../direct/pile.rs"]
mod pile;
#[path = "../direct/raster.rs"]
mod raster;
#[path = "../../src/sim.rs"]
mod sim;
#[path = "../../src/sprites.rs"]
mod sprites;

use clap::Parser;
use config::SnowConfig;
use paint::{Painter, Part, mark_changes};
use raster::{Bands, Canvas, Rect, over};
use sim::{Cursor, Decor, Scene, WindowRect};
use std::time::{Duration, Instant};

const STEP: f32 = 1.0 / 60.0;

/// Time this thread has spent on a core. Unlike a clock, it stands still while others run.
fn worked() -> Duration {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut time) };
    Duration::new(time.tv_sec as u64, time.tv_nsec as u32)
}

/// A picture that starts as a desktop.
struct Picture {
    width: i32,
    height: i32,
    pixels: Vec<u32>,
}

#[derive(Clone, Copy)]
enum Desktop {
    Dark,
    Light,
}

impl Picture {
    fn new(width: i32, height: i32, fill: u32) -> Self {
        Self {
            width,
            height,
            pixels: vec![fill; (width * height) as usize],
        }
    }

    fn desktop(width: i32, height: i32, style: Desktop, windows: &[WindowRect]) -> Self {
        let (top, bottom, window, border) = match style {
            Desktop::Dark => ([24, 28, 48], [52, 44, 72], 0xff1e_1e2e, 0xff89_b4fa),
            Desktop::Light => ([214, 226, 240], [244, 236, 230], 0xffef_f1f5, 0xff7c_8fb0),
        };
        let mut picture = Self::new(width, height, 0);
        for y in 0..height {
            let t = y as f32 / height as f32;
            let mix = |i: usize| (top[i] as f32 + (bottom[i] as f32 - top[i] as f32) * t) as u32;
            let color = 0xff00_0000 | mix(0) << 16 | mix(1) << 8 | mix(2);
            picture.pixels[(y * width) as usize..((y + 1) * width) as usize].fill(color);
        }
        for w in windows {
            let (x, y, r, b) = (
                w.x as i32,
                w.y as i32,
                (w.x + w.w) as i32,
                (w.y + w.h) as i32,
            );
            picture.fill(
                Rect {
                    x0: x - 2,
                    y0: y - 2,
                    x1: r + 2,
                    y1: b + 2,
                },
                border,
            );
            picture.fill(
                Rect {
                    x0: x,
                    y0: y,
                    x1: r,
                    y1: b,
                },
                window,
            );
        }
        picture
    }

    fn fill(&mut self, rect: Rect, color: u32) {
        let rect = rect.clip(self.width, self.height);
        for y in rect.y0..rect.y1 {
            let row = (y * self.width) as usize;
            self.pixels[row + rect.x0 as usize..row + rect.x1 as usize].fill(color);
        }
    }

    fn compose(&mut self, layer: &[u32]) {
        for (pixel, source) in self.pixels.iter_mut().zip(layer) {
            *pixel = over(*source, *pixel);
        }
    }

    fn crop(&self, rect: Rect, zoom: i32) -> Self {
        let (width, height) = ((rect.x1 - rect.x0) * zoom, (rect.y1 - rect.y0) * zoom);
        let mut out = Self::new(width, height, 0xff00_0000);
        for y in 0..height {
            for x in 0..width {
                let (sx, sy) = (rect.x0 + x / zoom, rect.y0 + y / zoom);
                if sx >= 0 && sy >= 0 && sx < self.width && sy < self.height {
                    out.pixels[(y * width + x) as usize] =
                        self.pixels[(sy * self.width + sx) as usize];
                }
            }
        }
        out
    }

    fn stack(parts: &[Self]) -> Self {
        let width = parts.iter().map(|part| part.width).max().unwrap();
        let height = parts.iter().map(|part| part.height + 6).sum::<i32>() - 6;
        let mut out = Self::new(width, height, 0xff80_8080);
        let mut top = 0;
        for part in parts {
            for y in 0..part.height {
                let (from, to) = ((y * part.width) as usize, ((top + y) * width) as usize);
                out.pixels[to..to + part.width as usize]
                    .copy_from_slice(&part.pixels[from..from + part.width as usize]);
            }
            top += part.height + 6;
        }
        out
    }

    fn save(&self, path: &str) {
        let file = std::fs::File::create(path).expect("create the picture");
        let mut encoder = png::Encoder::new(file, self.width as u32, self.height as u32);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let bytes: Vec<u8> = self
            .pixels
            .iter()
            .flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8])
            .collect();
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&bytes)
            .unwrap();
        println!("{path}");
    }
}

/// The snow alone, on nothing.
fn layer(
    scene: &Scene,
    painter: &mut Painter,
    config: &SnowConfig,
    time: f64,
    now: Instant,
) -> Vec<u32> {
    let (width, height) = (scene.width as i32, scene.height as i32);
    painter.update_piles(scene, config, now);
    let items = painter.arrange(scene, config, time, Some(0.0), &[], Part::Everything);
    let mut everything = Bands::new(width, height, 64, 0);
    everything.mark(Rect {
        x0: 0,
        y0: 0,
        x1: width,
        y1: height,
    });
    everything.settle();
    let mut pixels = vec![0u32; (width * height) as usize];
    painter.paint(
        &mut Canvas {
            pixels: &mut pixels,
            width,
            height,
        },
        &items,
        &everything,
        true,
    );
    pixels
}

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

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (command, out) = (
        args.first().map_or("", String::as_str),
        args.get(1).map_or("", String::as_str),
    );
    let options = std::iter::once("look".to_string()).chain(args.iter().skip(2).cloned());
    let config = config::load(cli::Args::parse_from(options));
    match command {
        "still" => still(out, &config),
        "trails" => trails(out, &config),
        "dig" => dig(out, &config),
        "sprites" => sprites(out, &config),
        "bench" => bench(&config),
        "micro" => micro(),
        _ => eprintln!("usage: look still|trails|dig|sprites|bench OUT.png [hyprsnow options]"),
    }
}

fn still(out: &str, config: &SnowConfig) {
    let (width, height) = (1280, 720);
    let windows = [
        window(1, 90.0, 250.0, 480.0, 330.0),
        window(2, 640.0, 180.0, 540.0, 400.0),
    ];
    let mut scene = Scene::new((0.0, 0.0), width as f32, height as f32, config, 7);
    scene.set_windows(
        &windows,
        &[1, 2],
        Decor {
            border: 2.0,
            ..Decor::default()
        },
        0.0,
        config,
    );
    let mut painter = Painter::new(config, 1.0);
    let start = Instant::now();
    let mut time = 0.0;
    let minutes =
        std::env::var("MINUTES").map_or(4, |text| text.parse().expect("a number of minutes"));
    for _ in 0..60 * 60 * minutes {
        time += STEP as f64;
        scene.step(STEP, time, config, None);
    }
    let snow = layer(&scene, &mut painter, config, time, start);
    let mut parts = Vec::new();
    for style in [Desktop::Dark, Desktop::Light] {
        let mut picture = Picture::desktop(width, height, style, &windows);
        picture.compose(&snow);
        parts.push(picture);
    }
    let close = Rect {
        x0: 640,
        y0: 140,
        x1: 960,
        y1: 230,
    };
    let zooms: Vec<Picture> = parts.iter().map(|part| part.crop(close, 4)).collect();
    parts.extend(zooms);
    Picture::stack(&parts).save(out);
}

fn trails(out: &str, config: &SnowConfig) {
    let (width, height) = (1280, 720);
    let mut scene = Scene::new((0.0, 0.0), width as f32, height as f32, config, 7);
    let mut painter = Painter::new(config, 1.0);
    let start = Instant::now();
    let mut time = 0.0;
    for _ in 0..200 {
        time += STEP as f64;
        scene.step(STEP, time, config, None);
    }
    // Keep a handful of near flakes, high enough on the screen to fall for a while.
    scene
        .flakes
        .retain(|flake| flake.y < 260.0 && flake.y > -40.0);
    let keep = scene.flakes.len().saturating_sub(9);
    scene.flakes.drain(..keep);
    scene.distant_count = 0;
    let mut picture = Picture::new(width, height, 0xff14_1826);
    for frame in 0..60 * 6 {
        if frame % 8 == 0 {
            picture.compose(&layer(&scene, &mut painter, config, time, start));
        }
        time += STEP as f64;
        scene.step(STEP, time, config, None);
    }
    picture.save(out);
}

/// The pointer goes through the snow on the ground, or on a window when the pile is not that tall.
fn dig(out: &str, config: &SnowConfig) {
    let (width, height) = (960, 200);
    let mut scene = Scene::new((0.0, 0.0), width as f32, height as f32, config, 7);
    let mut painter = Painter::new(config, 1.0);
    let start = Instant::now();
    let depth = (config.pile_height * 1.5).min(120.0);
    for (i, bin) in scene.piles[0].bins.iter_mut().enumerate() {
        let x = i as f32 * sim::BIN;
        *bin = depth * (0.72 + 0.1 * (x * 0.013).sin() + 0.06 * (x * 0.041 + 1.0).sin());
    }
    scene.flakes.clear();
    scene.visibility = 1.0;
    let mut parts = Vec::new();
    let mut time = 0.0;
    let volume = |scene: &Scene| scene.piles[0].volume();
    let before = volume(&scene);
    for frame in 0..60 * 8 {
        // One stroke to the right, one back, then hands off.
        let t = frame as f32 / 60.0;
        let (x, vx) = match t {
            t if t < 0.8 => (180.0 + t / 0.8 * 560.0, 700.0),
            t if t < 1.0 => (740.0, 0.0),
            t if t < 1.8 => (740.0 - (t - 1.0) / 0.8 * 340.0, -425.0),
            _ => (-500.0, 0.0),
        };
        let cursor = Cursor {
            x,
            y: height as f32 - depth * 0.45,
            vx,
            vy: 0.0,
            radius: config.cursor_radius,
        };
        time += STEP as f64;
        scene.step(STEP, time, config, Some(cursor));
        scene.flakes.clear();
        if [12, 30, 47, 80, 107, 130, 180, 300, 479].contains(&frame) {
            let mut picture = Picture::desktop(width, height, Desktop::Dark, &[]);
            picture.compose(&layer(
                &scene,
                &mut painter,
                config,
                time,
                start + Duration::from_secs(frame),
            ));
            parts.push(picture);
            println!(
                "{t:4.1} s: {:5.1} % of the snow is lying there, {:4.1} % is in the air",
                volume(&scene) / before * 100.0,
                scene.airborne() / before * 100.0,
            );
        }
    }
    Picture::stack(&parts).save(out);
}

fn sprites(out: &str, config: &SnowConfig) {
    let (width, height) = (280, 84);
    let mut scene = Scene::new((0.0, 0.0), width as f32, height as f32, config, 7);
    let mut painter = Painter::new(config, 1.0);
    scene.visibility = 1.0;
    let mut parts = Vec::new();
    // Roll a large crowd, sort it by size and lay it out in rows.
    let mut crowd = Scene::new((0.0, 0.0), 1920.0, 1080.0, config, 11).flakes;
    crowd.sort_by(|a, b| b.radius.total_cmp(&a.radius));
    let step = crowd.len() / 60;
    scene.flakes = crowd.into_iter().step_by(step.max(1)).take(60).collect();
    for (i, flake) in scene.flakes.iter_mut().enumerate() {
        flake.x = 10.0 + (i % 15) as f32 * 18.5 + 0.3;
        flake.y = 12.0 + (i / 15) as f32 * 20.0 + 0.4;
        flake.appear();
    }
    scene.piles.clear();
    let snow = layer(&scene, &mut painter, config, 0.0, Instant::now());
    for color in [0xff1e_1e2e, 0xffef_f1f5, 0xffff_ffff] {
        let mut picture = Picture::new(width, height, color);
        picture.compose(&snow);
        parts.push(picture.crop(
            Rect {
                x0: 0,
                y0: 0,
                x1: width,
                y1: height,
            },
            4,
        ));
    }
    Picture::stack(&parts).save(out);
}

/// The speed this core really runs at, in GHz: a chain of multiplications takes three cycles each.
fn clock_speed() -> f64 {
    let start = worked();
    let mut x = std::hint::black_box(3u64);
    for _ in 0..2_000_000 {
        x = x.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        // Keeps the compiler from working it out.
        unsafe { std::arch::asm!("/* {0} */", inout(reg) x) };
    }
    std::hint::black_box(x);
    6e6 / (worked() - start).as_secs_f64() / 1e9
}

fn micro() {
    use raster::{Placement, Sprite};
    let speed = clock_speed();
    let mut pixels = vec![0u32; 256 * 256];
    for (size, half) in [(12usize, 5.0f32), (16, 6.5), (24, 10.0), (48, 20.0)] {
        for (squeeze, tint) in [(1.0f32, 1.0f32), (0.8, 1.0), (0.3, 1.0), (0.8, 1.1)] {
            let disc: Vec<u32> = (0..size * size)
                .map(|i| {
                    let middle = size as f32 / 2.0 - 0.5;
                    let (x, y) = ((i % size) as f32 - middle, (i / size) as f32 - middle);
                    if x.hypot(y) <= middle * 0.8 {
                        0xffff_ffff
                    } else {
                        0
                    }
                })
                .collect();
            let sprite = Sprite::new(size, &disc);
            let all = Rect {
                x0: 0,
                y0: 0,
                x1: 256,
                y1: 256,
            };
            let start = worked();
            let rounds = 100_000;
            for i in 0..rounds {
                let at = Placement {
                    x: 100.3 + (i % 7) as f32 * 0.31,
                    y: 90.7 + (i % 5) as f32 * 0.27,
                    half,
                    matrix: [squeeze, 0.0, 0.0, 1.0],
                };
                let mut canvas = Canvas {
                    pixels: &mut pixels,
                    width: 256,
                    height: 256,
                };
                canvas.sprite(&sprite, at, 0.7, [tint; 3], std::iter::once(all));
            }
            let cycles = (worked() - start).as_secs_f64() * speed * 1e9 / rounds as f64;
            let area = std::f32::consts::PI * half * half * squeeze;
            println!(
                "{size:3} texels, half {half:4}, squeeze {squeeze}, tint {tint}: {cycles:6.0} cycles per sprite, {:5.1} per pixel",
                cycles / area as f64
            );
        }
    }
}

fn bench(config: &SnowConfig) {
    let (width, height) = (2560, 1600);
    let windows = [
        window(1, 90.0, 250.0, 1100.0, 900.0),
        window(2, 1300.0, 180.0, 1100.0, 900.0),
    ];
    let mut scene = Scene::new((0.0, 0.0), width as f32, height as f32, config, 7);
    scene.set_windows(&windows, &[1, 2], Decor::default(), 0.0, config);
    let mut painter = Painter::new(config, 1.0);
    let mut pixels = vec![0u32; (width * height) as usize];
    let mut area = Bands::new(width, height, 16, 0);
    let (mut shown, mut version) = (Vec::new(), 0);
    let start = Instant::now();
    let mut spent = [Duration::ZERO; 5];
    let (mut time, mut sprites) = (0.0, 0);
    let frames = 60 * 60;
    let mut speeds = Vec::new();
    for frame in 0..frames + 600 {
        if frame % 300 == 0 {
            speeds.push(clock_speed());
        }
        if frame == 600 {
            spent = [Duration::ZERO; 5];
            sprites = 0;
        }
        time += STEP as f64;
        let mut clock = worked();
        let mut lap = |i: usize| {
            let now = worked();
            spent[i] += now - clock;
            clock = now;
        };
        scene.step(STEP, time, config, None);
        lap(0);
        painter.update_piles(&scene, config, start + Duration::from_secs_f64(time));
        scene.piles_changed = false;
        lap(1);
        let items = painter.arrange(&scene, config, time, None, &shown, Part::Everything);
        lap(2);
        area.reset();
        mark_changes(&mut area, &shown, &items);
        painter.stale(version).for_each(|rect| area.mark(rect));
        area.settle();
        lap(3);
        painter.paint(
            &mut Canvas {
                pixels: &mut pixels,
                width,
                height,
            },
            &items,
            &area,
            true,
        );
        lap(4);
        sprites += items.len();
        shown = items;
        version = painter.version();
    }
    speeds.sort_by(f64::total_cmp);
    let speed = speeds[speeds.len() / 2];
    // In thousands of cycles, because laptops change their clock all the time.
    let per = |i: usize| spent[i].as_secs_f64() * 1e6 / frames as f64 * speed;
    let total: f64 = (0..5).map(per).sum();
    println!(
        "{} sprites, kilocycles per frame: step {:.0}, piles {:.0}, arrange {:.0}, damage {:.0}, paint {:.0}, together {total:.0} ({:.0} us at {speed:.2} GHz, {:.1} Mcycles/s at 60 fps)",
        sprites / frames as usize,
        per(0),
        per(1),
        per(2),
        per(3),
        per(4),
        total / speed,
        total * 0.06,
    );
}
