# hyprsnow

A snow overlay for Wayland/Hyprland. Snowflakes drift down across your screen, get pushed around by the wind, and pile
up on top of your windows and at the bottom of the screen.

https://github.com/user-attachments/assets/2a56d889-c336-48d6-a13f-fba55e9aadbb

## What it does

- **Depth.** Far flakes are small, dim and slow. Near ones are large and bright, and a few pass close enough to be out
  of focus. Larger flakes are drawn as six-armed crystals that turn as they fall.
- **Layers.** Set `layer = "both"` to see distant flakes behind windows while nearby flakes fall in front. Both layers
  share the configured flake count. Only nearby flakes settle on windows and the ground.
- **Wind.** Each flake flutters on its own, and all of them follow gusts that sweep across the screen and small eddies
  that make them wander. You can add a steady wind on top.
- **Accumulation.** Snow builds up on the top edge of every visible window and on the ground. It slumps when it gets too
  steep, melts slowly, and falls off when the window moves or closes. Set `window_collision = false` to let the snow
  fall past windows and only pile up on the ground.
- **Pointer.** Flakes steer around the mouse pointer, and sweeping the pointer through lying snow knocks it off.
- **Monitors.** Every monitor gets its own snow, at its own scale. Monitors can be plugged in and out while it runs.
- **Fullscreen.** The snow fades out on a monitor that shows a fullscreen window, and comes back afterwards. With every
  monitor in fullscreen, hyprsnow stops drawing and sleeps.

## Quickstart

```bash
cargo run --release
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

To start it with Hyprland, add `hyprsnow` to your autostart.

## Usage

```bash
hyprsnow [OPTIONS]
```

### Options

Every option can be set in the config file, and most have a command line flag. The flag is the config key with dashes,
for example `pile_height` is `--pile-height`.

| Config key           | Flag                      | Default     | Description                                                                             |
|----------------------|---------------------------|-------------|-----------------------------------------------------------------------------------------|
| `intensity`          | `--intensity <1-10>`      | `3`         | How much snow. The number of flakes also scales with the size of the monitor.           |
| `size_min`           | `--size-min <float>`      | `2.0`       | Radius of the smallest flakes, in pixels.                                               |
| `size_max`           | `--size-max <float>`      | `5.0`       | Radius of the largest flakes, in pixels.                                                |
| `speed_min`          | `--speed-min <float>`     | `30.0`      | Fall speed of the slowest flakes, in pixels/second.                                     |
| `speed_max`          | `--speed-max <float>`     | `80.0`      | Fall speed of the fastest flakes, in pixels/second.                                     |
| `drift`              | `--drift <float>`         | `20.0`      | Side to side flutter of each flake. 0 = none, 30 = strong.                              |
| `wind`               | `--wind <float>`          | `0.0`       | Steady wind in pixels/second. Positive blows right, negative left.                      |
| `gusts`              | `--gusts <float>`         | `1.0`       | Strength of the gusts that come and go. 0 = none.                                       |
| `turbulence`         | `--turbulence <float>`    | `1.0`       | Strength of the small eddies that make flakes wander. 0 = none.                         |
| `depth`              | `--depth <0-1>`           | `1.0`       | Depth effect. 0 makes all flakes equally bright and sharp.                              |
| `crystals`           | `--no-crystals`           | `true`      | Draw larger flakes as crystals. Off draws every flake as a dot.                         |
| `color`              | `--color <hex>`           | `"#ffffff"` | Color of the snow.                                                                      |
| `max_opacity`        | `--max-opacity <0-1>`     | `1.0`       | Opacity of the brightest flakes. 0.0 = invisible, 1.0 = solid.                          |
| `pile_height`        | `--pile-height <float>`   | `12.0`      | How high snow piles up on a window, in pixels. 0 turns accumulation off.                |
| `melt_time`          | `--melt-time <seconds>`   | `300.0`     | How long lying snow takes to melt. Lower values keep the piles thinner.                 |
| `window_collision`   | `--no-window-collision`   | `true`      | Let snow land on windows. Off, it falls past them and only settles on the ground.       |
| `cursor`             | `--no-cursor`             | `true`      | Let the mouse pointer push flakes around and knock snow off.                            |
| `cursor_radius`      |                           | `80.0`      | How far from the pointer flakes react, in pixels.                                       |
| `fps`                | `--fps <int>`             | `60`        | Frames per second. 0 follows the refresh rate of the monitor.                           |
| `layer`              | `--layer <name>`          | `"overlay"` | `overlay` or `top` in front, `bottom` or `background` behind, `both` on both sides.    |
| `show_on_fullscreen` | `--show-on-fullscreen`    | `false`     | Keep snowing over fullscreen windows.                                                   |
| `monitors`           | `--monitor <name...>`     | all         | Only snow on these outputs, for example `{ "DP-1" }`. See `hyprctl monitors`.           |
| `image_paths`        | `--image-path <path...>`  | none        | Images to use as snowflakes instead of the built-in ones. Use a transparent background. |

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
    wind = 15.0,
    gusts = 1.0,
    color = "#eaf4ff",
    pile_height = 12.0,
    max_opacity = 1.0,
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

Command line flags override the config file, and keep overriding it after a reload.

### Some looks to try

```lua
-- A calm night: slow, sparse, no wind
return { intensity = 2, speed_max = 50, gusts = 0, turbulence = 0.5 }
```

```lua
-- A blizzard
return { intensity = 10, wind = 220, gusts = 2, speed_min = 60, speed_max = 140, pile_height = 20 }
```

```lua
-- The old flat look: plain dots, no wind, nothing piles up
return { depth = 0, crystals = false, gusts = 0, turbulence = 0, pile_height = 0, cursor = false }
```

### Migrating from `hyprsnow.conf`

The old hyprlang `hyprsnow.conf` is no longer read. Move the values out of the `general { }` block into the returned
table, and replace the repeated `image_path = ...` lines with a single `image_paths = { ... }` list.

## Hyprland Integration

hyprsnow reads the monitors and windows from Hyprland's IPC sockets. It reacts to Hyprland's events, and also checks a
few times a second, so it keeps up when you drag or resize a window with the mouse.

Unless `window_collision` is off, snow settles on the part of a window's top edge that you can actually see. An edge
that is covered by a floating window or sits on a hidden workspace collects nothing, but keeps the snow it already had
for when it comes back. The ledge follows your `general:border_size` and `decoration:rounding`,
and the outer edge of the shadow when `decoration:shadow:sharp` is on.

On a compositor other than Hyprland, hyprsnow still snows on the active output and piles snow at the bottom of the
screen, as long as the compositor supports the layer shell protocol. There are no window ledges, no pointer effects and
no fullscreen detection there.

## Performance

hyprsnow redraws the whole overlay every frame, so it is never free. On a 2560x1600 laptop panel at the default 60 fps
it uses about 7% of one CPU core. Lower `fps` to trade smoothness for battery: 30 uses a little over half of that. Battery
impact has not been measured.

On a 1920×1080 headless Hyprland output at scale 1, the release build used 5.7% of one CPU core with
`--layer overlay` and 6.5% with `--layer both`. Each figure averages two 12-second samples of the hyprsnow
process at the default intensity and 60 fps. GPU and compositor time are outside this measurement.

## Dependencies

- Hyprland
- Rust
- libxkbcommon (build-time, e.g. `libxkbcommon` on Arch, `libxkbcommon-dev` on Debian/Ubuntu)

