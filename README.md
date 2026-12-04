# hyprsnow

A snow overlay for Wayland/Hyprland. Snowflakes fall across your screen, land on window titlebars and the screen bottom,
then melt away.

https://github.com/user-attachments/assets/634c215b-2aa7-40e0-9172-222355349400

## Note

This is a project made for fun and not tested for performance or battery usage.

## Quickstart

```bash
cargo run
```

## Installation

```bash
cargo build --release
cp target/release/hyprsnow ~/.local/bin/
```

OR

```
cargo install hyprsnow
```

OR

```
cargo install --path .
```

## Usage

```bash
hyprsnow [OPTIONS]
```

### Options

| Option                    | Description                                                                                                                                          |
|---------------------------|------------------------------------------------------------------------------------------------------------------------------------------------------|
| `--intensity <1-10>`      | Snow intensity (default: 3)                                                                                                                          |
| `--size-min <float>`      | Minimum snowflake size in pixels (default: 2.0)                                                                                                      |
| `--size-max <float>`      | Maximum snowflake size in pixels (default: 5.0)                                                                                                      |
| `--speed-min <float>`     | Minimum fall speed in pixels/second (default: 30.0)                                                                                                  |
| `--speed-max <float>`     | Maximum fall speed in pixels/second (default: 80.0)                                                                                                  |
| `--drift <float>`         | Horizontal drift intensity, 0 = none, 30 = strong (default: 20.0)                                                                                    |
| `--max-opacity <float>`   | Maximum snowflake opacity, 0.0 = invisible, 1.0 = solid (default: 1.0)                                                                               |
| `--image-path <String[]>` | Optional list of image file paths used for rendering snowflakes. If not provided, or if the list is empty, default circular snowflakes will be used. |

## Configuration

hyprsnow is configured in Lua, like Hyprland. Create `~/.config/hypr/hyprsnow.lua` and return a table:

```lua
return {
    intensity = 5,
    size_min = 2.0,
    size_max = 5.0,
    speed_min = 30.0,
    speed_max = 80.0,
    drift = 20.0,
    max_opacity = 1.0,
    image_paths = {
        "/path/to/snowflake/image.png",
        "/path/to/snowflake/image2.png",
    },
}
```

All keys are optional. Missing keys use the defaults listed under [Options](#options). The file is plain Lua, so you can
use variables, loops, `os.getenv`, and so on:

```lua
local flakes = os.getenv("HOME") .. "/Pictures/flakes"

return {
    intensity = 4,
    image_paths = { flakes .. "/small.png", flakes .. "/big.png" },
}
```

The config is reloaded when the file changes. If an edit has an error, hyprsnow prints it and keeps the previous config.

**Note: CLI arguments override config file values unless you changed the config after starting hyprsnow. Hotreload
changes supercede CLI args.**

### Migrating from `hyprsnow.conf`

The old hyprlang `hyprsnow.conf` is no longer read. Move the values out of the `general { }` block into the returned
table, and replace the repeated `image_path = ...` lines with a single `image_paths = { ... }` list.

## Hyprland Integration

hyprsnow listens to Hyprland IPC events and updates window positions in real-time. Snowflakes will land on the top edge
of your windows as you open, close, move, or resize them.

## Dependencies

- Hyprland
- Rust
- libxkbcommon (build-time, e.g. `libxkbcommon` on Arch, `libxkbcommon-dev` on Debian/Ubuntu)

