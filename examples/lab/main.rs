//! Offscreen harness: runs the real simulation and the real renderer without a compositor.
//!
//! `cargo run --release --example lab -- repro <out-dir>` reproduces the seam bug.
#![allow(dead_code)]

#[path = "../../src/cli.rs"]
mod cli;
#[path = "../../src/config.rs"]
mod config;
#[path = "../../src/render.rs"]
mod render;
#[path = "../../src/sim.rs"]
mod sim;
#[path = "../../src/sprites.rs"]
mod sprites;

mod offscreen;
mod repro;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["repro", out] => {
            std::fs::create_dir_all(out).expect("create the output directory");
            repro::run(out);
        }
        _ => eprintln!("usage: lab repro <out-dir>"),
    }
}
