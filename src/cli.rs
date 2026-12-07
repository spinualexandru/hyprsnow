use crate::config::{SnowLayer, parse_color};
use clap::Parser;

#[derive(Parser, Clone)]
#[command(name = "hyprsnow", version)]
#[command(about = "Snow overlay for Wayland/Hyprland")]
#[command(after_help = "Flags override ~/.config/hypr/hyprsnow.lua, also after a hot reload.")]
pub struct Args {
    /// Snow intensity (1-10)
    #[arg(long, value_parser = clap::value_parser!(u8).range(1..=10))]
    pub intensity: Option<u8>,

    /// Minimum snowflake size in pixels
    #[arg(long)]
    pub size_min: Option<f32>,

    /// Maximum snowflake size in pixels
    #[arg(long)]
    pub size_max: Option<f32>,

    /// Minimum fall speed in pixels/second
    #[arg(long)]
    pub speed_min: Option<f32>,

    /// Maximum fall speed in pixels/second
    #[arg(long)]
    pub speed_max: Option<f32>,

    /// Side to side flutter of each flake (0 = none, 30 = strong)
    #[arg(long)]
    pub drift: Option<f32>,

    /// Maximum snowflake opacity (0.0-1.0)
    #[arg(long)]
    pub max_opacity: Option<f32>,

    /// Steady wind in pixels/second, negative blows left
    #[arg(long, allow_negative_numbers = true)]
    pub wind: Option<f32>,

    /// Strength of wind gusts (0 = none, 1 = normal)
    #[arg(long)]
    pub gusts: Option<f32>,

    /// Strength of the small eddies in the air (0 = none, 1 = normal)
    #[arg(long)]
    pub turbulence: Option<f32>,

    /// Depth effect: far flakes small and dim, near ones big and blurred (0.0-1.0)
    #[arg(long)]
    pub depth: Option<f32>,

    /// Snow color as hex, for example "#cfe8ff"
    #[arg(long, value_parser = parse_color)]
    pub color: Option<[u8; 3]>,

    /// How high snow piles up on windows, in pixels (0 = no accumulation)
    #[arg(long)]
    pub pile_height: Option<f32>,

    /// Seconds for lying snow to melt away
    #[arg(long)]
    pub melt_time: Option<f32>,

    /// Frames per second (0 = follow the monitor)
    #[arg(long)]
    pub fps: Option<u32>,

    /// Layer to draw on: background, bottom, top, overlay, or both (bottom and overlay)
    #[arg(long)]
    pub layer: Option<SnowLayer>,

    /// Only snow on these monitors, by output name (default: all)
    #[arg(long, num_args(1..), value_name = "OUTPUT")]
    pub monitor: Option<Vec<String>>,

    /// Draw every flake as a plain dot
    #[arg(long)]
    pub no_crystals: bool,

    /// Do not let the pointer disturb the snow
    #[arg(long)]
    pub no_cursor: bool,

    /// Let snow fall past windows instead of landing on them
    #[arg(long)]
    pub no_window_collision: bool,

    /// Keep snowing over fullscreen windows
    #[arg(long)]
    pub show_on_fullscreen: bool,

    /// Paths to custom snowflake images, with a transparent background (e.g. PNG).
    /// Without this, flakes are drawn by hyprsnow
    #[arg(long, num_args(1..), value_name = "PATH")]
    pub image_path: Option<Vec<String>>,
}
