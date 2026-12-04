mod app;
mod cli;
mod config;
mod hyprland;
mod render;
mod sim;
mod sprites;

use clap::Parser;
use iced_layershell::settings::{LayerShellSettings, Settings, StartMode};

fn main() -> Result<(), iced_layershell::Error> {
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
        // No surface at startup. The app opens one per monitor once it knows the monitors.
        layer_settings: LayerShellSettings {
            start_mode: StartMode::Background,
            ..Default::default()
        },
        antialiasing: false,
        ..Default::default()
    })
    .run()
}
