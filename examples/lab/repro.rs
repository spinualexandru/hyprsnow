//! Follows the steps from the bug report and measures the dark lines.

use crate::config::SnowConfig;
use crate::offscreen::{self, Shot};
use crate::sim::{Cursor, Scene};
use crate::sprites::Sprites;
use iced::Color;

const WIDTH: f32 = 960.0;
const HEIGHT: f32 = 540.0;
const DT: f32 = 1.0 / 60.0;

/// "Enable the snow overlay with high melt time and high pile height."
pub fn config() -> SnowConfig {
    SnowConfig {
        intensity: 10,
        pile_height: 150.0,
        melt_time: 86_400.0,
        ..SnowConfig::default()
    }
}

/// "Wait for snow to accumulate into large piles."
pub fn big_pile(cfg: &SnowConfig) -> (Scene, f64) {
    let mut scene = Scene::new((0.0, 0.0), WIDTH, HEIGHT, cfg, 7);
    let mut time = 0.0;
    for _ in 0..60 * 60 * 25 {
        scene.step(DT, time, cfg, None);
        time += DT as f64;
    }
    (scene, time)
}

/// "Try to move snow with the cursor." One sweep across the pile and a short wait.
pub fn sweep(scene: &mut Scene, time: &mut f64, cfg: &SnowConfig, wait: f32) {
    let ground = scene.height;
    let depth = scene.piles[0].height_at(WIDTH / 2.0);
    let speed = 900.0;
    let mut x = 300.0;
    while x < 660.0 {
        let cursor = Cursor {
            x,
            // Dips into the pile and comes out again.
            y: ground - depth + 30.0 * ((x - 300.0) / 360.0 * std::f32::consts::PI).sin(),
            vx: speed,
            vy: 0.0,
            radius: cfg.cursor_radius,
        };
        scene.step(DT, *time, cfg, Some(cursor));
        *time += DT as f64;
        x += speed * DT;
    }
    for _ in 0..(wait / DT) as usize {
        scene.step(DT, *time, cfg, None);
        *time += DT as f64;
    }
}

/// Pixels inside the pile that are clearly darker than the snow on both sides of them.
pub fn dark_lines(shot: &Shot, scene: &Scene, scale: f32) -> (usize, f32) {
    let pile = &scene.piles[0];
    let (mut count, mut worst) = (0, 0.0f32);
    for x in 3..shot.width - 3 {
        let logical = (x as f32 + 0.5) / scale;
        // Stay clear of the soft surface and of anything lower next to it.
        let lowest = (-2..=2)
            .map(|i| pile.height_at(logical + i as f32 * 4.0))
            .fold(f32::MAX, f32::min);
        let top = ((pile.y - lowest + 6.0) * scale).ceil().max(0.0) as u32;
        for y in top..shot.height {
            let here = shot.luma(x, y);
            let around = shot.luma(x - 3, y).min(shot.luma(x + 3, y));
            if around - here > 6.0 {
                count += 1;
                worst = worst.max(around - here);
            }
        }
    }
    (count, worst)
}

/// Where the current geometry must leave a gap: neighbouring quads offset their shared corner
/// along two different normals. Returns (x, widest gap, rim y) for every joint that opens.
fn predicted_gaps(scene: &Scene) -> Vec<(f32, f32, f32)> {
    let pile = &scene.piles[0];
    let bins = &pile.bins;
    let last = bins.len() - 1;
    let smooth = |i: usize| {
        0.25 * bins[i.saturating_sub(1)] + 0.5 * bins[i] + 0.25 * bins[(i + 1).min(last)]
    };
    let points: Vec<(f32, f32)> = (0..bins.len() - 1)
        .step_by(2)
        .map(|i| {
            (
                (i + 1) as f32 * 4.0,
                pile.y - (smooth(i) + smooth(i + 1)) / 2.0,
            )
        })
        .collect();
    let normal_x = |a: (f32, f32), b: (f32, f32)| {
        let (ex, ey) = (b.0 - a.0, b.1 - a.1);
        -ey / (ex * ex + ey * ey).sqrt()
    };
    points
        .windows(3)
        .filter_map(|p| {
            // The left quad ends at x - n1 * 0.8, the right one starts at x - n2 * 0.8.
            let gap = 0.8 * (normal_x(p[0], p[1]) - normal_x(p[1], p[2]));
            (gap > 0.0).then_some((p[1].0, gap, p[1].1))
        })
        .collect()
}

/// Compares the dark lines in the picture with the gaps the geometry predicts.
fn explain(shot: &Shot, scene: &Scene, scale: f32) {
    let gaps = predicted_gaps(scene);
    let (mut explained, mut total) = (0, 0);
    let pile = &scene.piles[0];
    for x in 3..shot.width - 3 {
        let logical = (x as f32 + 0.5) / scale;
        let lowest = (-2..=2)
            .map(|i| pile.height_at(logical + i as f32 * 4.0))
            .fold(f32::MAX, f32::min);
        let top = ((pile.y - lowest + 6.0) * scale).ceil().max(0.0) as u32;
        for y in top..shot.height {
            let around = shot.luma(x - 3, y).min(shot.luma(x + 3, y));
            if around - shot.luma(x, y) <= 6.0 {
                continue;
            }
            total += 1;
            let ly = (y as f32 + 0.5) / scale;
            explained += gaps.iter().any(|(gx, width, rim)| {
                // The wedge narrows to nothing at the ground.
                let here = width * ((pile.y - ly) / (pile.y - rim)).clamp(0.0, 1.0);
                (logical - gx).abs() <= here + 0.5 / scale
            }) as usize;
        }
    }
    let widest = gaps.iter().map(|g| g.1).fold(0.0, f32::max);
    println!(
        "  -> {explained} of {total} dark pixels lie inside a predicted wedge (widest {widest:.2} px)"
    );
}

pub fn run(out: &str) {
    let cfg = config();
    let sprites = Sprites::new(&cfg);
    let (mut scene, mut time) = big_pile(&cfg);
    println!(
        "pile after 25 minutes: {:.0} px at the middle",
        scene.piles[0].height_at(WIDTH / 2.0)
    );
    // Leave only the pile in the picture.
    scene.flakes.clear();

    let background = Color::from_rgb8(0x14, 0x16, 0x1e);
    let mut gpu = offscreen::wgpu_renderer(None);
    let mut cpu = offscreen::software_renderer();

    println!(
        "{:<22} {:>6} {:>12} {:>8}",
        "state", "scale", "dark pixels", "worst"
    );
    for (state, wait) in [("untouched", -1.0), ("just swept", 0.0), ("1 s later", 1.0)] {
        if wait >= 0.0 {
            sweep(&mut scene, &mut time, &cfg, wait);
        }
        scene.debris.clear();
        for scale in [1.0, 1.25, 1.5, 2.0] {
            for (name, renderer) in [("wgpu", &mut gpu), ("tiny-skia", &mut cpu)] {
                let shot =
                    offscreen::draw(renderer, &scene, &sprites, &cfg, time, scale, background);
                let (count, worst) = dark_lines(&shot, &scene, scale);
                println!(
                    "{:<22} {scale:>6} {count:>12} {worst:>8.0}",
                    format!("{state}, {name}")
                );
                if count > 0 && name == "wgpu" {
                    explain(&shot, &scene, scale);
                }
                let slug = state.replace(' ', "-");
                shot.save(&format!("{out}/{slug}-{name}-{scale}.png"));
            }
        }
    }
}
