mod app;
mod cli;
mod config;
mod hyprland;
mod render;
mod sim;
mod sprites;

use clap::Parser;
use iced_layershell::settings::{LayerShellSettings, Settings, StartMode};

/// Asks Mesa to offer a surface with 8 bits of alpha before all others.
///
/// iced takes the first format it can use. With Mesa, that one has 10 bits for each color but only 2 for alpha. Four
/// levels of opacity are far too few for snow: on bright windows, soft flakes turn into grey discs.
fn prefer_smooth_alpha() {
    const OPTION: &str = "vk_wsi_force_bgra8_unorm_first";
    if std::env::var_os(OPTION).is_none() {
        // Safety: this runs first, so no other thread can be reading the environment.
        unsafe { std::env::set_var(OPTION, "true") };
    }
}

fn main() -> Result<(), iced_layershell::Error> {
    prefer_smooth_alpha();
    let config = config::load(cli::Args::parse());

    iced_layershell::daemon(
        move || app::boot(config.clone()),
        "hyprsnow",
        app::update,
        app::view,
    )
    .style(|_app, _theme| iced::theme::Style {
        background_color: iced::Color::TRANSPARENT,
        text_color: iced::Color::WHITE,
    })
    .subscription(app::subscription)
    .settings(Settings {
        // No surface at startup. The app opens surfaces once it knows the monitors.
        layer_settings: LayerShellSettings {
            start_mode: StartMode::Background,
            ..Default::default()
        },
        antialiasing: false,
        ..Default::default()
    })
    .run()
}
