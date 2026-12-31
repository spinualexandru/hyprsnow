# Snow lab

Two questions: how can hyprsnow cost much less, and how can the snow look more real?

The simulation, the flakes and the piles in `src` are new and are used by the app as well. The cheaper renderer is a
prototype in `examples/direct`. It does everything the app does and reads the same options and config file.

## Try it

```bash
cargo run --release                                   # the app, with the new snow
cargo run --release --example direct                  # the same snow with the cheaper renderer
cargo run --release --example look -- still out.png   # a picture, without a compositor
```

For petals, add `--image-path petal1.png petal2.png --size-min 6 --size-max 12` to any of them.

`direct` takes some settings from the environment. `SNOW_STATS=1` prints what a frame costs, `SNOW_BACKEND=shm` draws
without the GPU, and `SNOW_IDLE=180` stops after three minutes without any input. The others are at the top of
`examples/direct/main.rs`.

## What looks different

| | v1.0.5 | here |
|---|---|---|
| Flakes | discs and perfect stars that turn like wheels | lumpy clusters and a few stars that tilt and rock in 3D |
| On bright windows | speckled and grey, a bug | white with a thin, cool outline |
| Wind | pulls flakes together and leaves holes | spreads them evenly, with real swirls |
| Piles | sag slowly, a tall cliff stands for minutes | stand up to 45°, then slide to 32° within a second or two |
| Pointer | deletes 36 % of the snow it goes through | moves all of it: a trench, a wave, lumps over the edge |
| Dragging a window | drops all of its snow at once | keeps it at a gentle pace, loses it when yanked |
| Your own images | upright stickers that land on blue-white snow | tumble and show their backs. `direct` builds the drifts out of them, the app colors them |

v1.0.5 is on the left, `direct` on the right:

![Petals as upright stickers above white snow, and petals that tumble above drifts of petals](pictures/petals.jpg)

![Speckled grey flakes on a white window, and white flakes with a thin outline](pictures/snow.jpg)

![A pointer moves through a pile, from top to bottom. The snow vanishes, or it is thrown ahead](pictures/digging.jpg)

## Two bugs in v1.0.5

- **Black lines in large piles.** The pieces of a pile did not share their corners, so the desktop showed through where
  a slope changes. With the pointer digging in tall piles there were 158 black pixels in 24 pictures. With the fix there
  are none.
- **Grey flakes on bright windows.** iced takes the first surface format on the list. With Mesa that one has only 2 bits
  for opacity, so four levels. In a picture of a white window, 5,953 pixels were darker than the window. With the fix
  there are none. This was on Intel. AMD goes through the same code in Mesa, but was not tested.

![Black lines on the slopes of a pile, and the same without them](pictures/black-lines.png)

Both fixes are also on a branch of their own that starts at `main`: `fix/black-lines-and-grey-flakes`.

## What it costs

Millions of cycles per second, hyprsnow and Hyprland together, in the middle of three runs:

| Desktop | CPU: v1.0.5 | app | `direct` | GPU: v1.0.5 | app | `direct` |
|---|---|---|---|---|---|---|
| Empty | 232 | 211 | 213 | 332 | 307 | **97** |
| Opaque windows | 280 | 273 | 271 | 372 | 386 | **92** |
| See-through windows with blur, tiled | 281 | 269 | 359 | 513 | 527 | **167** |
| The same, floating | 291 | 287 | 721 | 592 | 598 | 293 |
| The same, with a large blur | 283 | 280 | 286 | 668 | 695 | 626 |

- "app" is the new snow with the old renderer. It costs what v1.0.5 costs.
- On an empty desktop or with opaque windows, `direct` takes 70 to 75 % off the GPU, for no more CPU time than before.
- With tiled see-through windows it takes two thirds off the GPU, for 28 % more CPU time.
- With floating see-through windows it takes half off the GPU, but needs two and a half times the CPU time. There
  Hyprland blurs live, once for every rectangle. With a large blur there is nothing to gain at all.
- `direct` takes about a quarter less memory, 23 MB instead of 30, and the program is 7 MB instead of 26. Without iced,
  the build would need about 190 crates instead of 378.

How it was measured: an isolated Hyprland 0.57.2 without a screen, at 2560x1600 and 60 fps with the default options, on
an Intel GPU. Cycles, because the clock speed changes all the time and makes percentages useless. The kernel is
included. Without snow, and with nothing else moving, all of these numbers are close to 0. `direct` was measured last,
with its final settings and on a quieter machine. That makes a difference of about 5 %.

How much the CPU pays for the GPU depends on how many rectangles are reported, and `SNOW_DAMAGE` sets that. This is from
another run, with see-through windows:

| Gaps that are closed | Tiled: CPU | GPU | Floating: CPU | GPU |
|---|---|---|---|---|
| All, so the whole screen | 189 | 543 | 199 | 561 |
| Up to 200 pixels (`64:200`) | 340 | 204 | 586 | 301 |
| Up to 128 pixels (`64:128`, the default) | 374 | 158 | 767 | 259 |
| Up to 64 pixels (`64:64`) | 449 | 172 | 1046 | 265 |

## Where the cost comes from

- The GPU does most of the work, and 97 % of that is not for hyprsnow but for Hyprland. It has to put the whole screen
  together again for every frame of the overlay, blur included. `iced` and `wgpu` have no way to say that only a few
  flakes moved.
- Saying so is not enough. For a layer surface Hyprland ignores the reported damage and redraws all of it. It does
  respect the damage of a *subsurface*. So the prototype shows its snow on a subsurface of an empty layer surface.
- Then the number of rectangles matters as much as their area. For each one Hyprland draws every window, border and
  layer once more, even those that are somewhere else, at about 28,000 CPU cycles per rectangle and frame. Boxes at any
  height also cut each other into slivers. Rows of 64 pixels came out best, with gaps of up to 128 pixels closed.
- Shared memory looks attractive for so few pixels, but Hyprland copies it rectangle by rectangle on every commit. A
  buffer from the GPU it takes as it is. That is why the prototype draws with OpenGL ES and has the processor only as a
  fallback.
- What does not change costs nothing, however elaborate it is. So piles can have light, shadow and grain.

`CRenderPass` in Hyprland already works out which parts of the damage touch an element, and then does not use it for
drawing. `hyprland-damage.patch` changes that. With it, Hyprland needs 42 % less CPU time for `direct` when the windows
float, 17 % less when they are tiled and see-through, and about the same as before on the other desktops.

## Is the picture still right?

Whoever redraws only parts of a screen can leave something behind. Screenshots do not show that, because Hyprland draws
everything again for them. So a private build of Hyprland wrote down its output buffer, once as it was after hundreds of
partial redraws and once after a complete one. In 119 comparisons, not a single pixel of snow was wrong: on five
desktops, at three scales, with one and two layers, with and without the GPU, and with and without the patch. The test
is a sharp one. When the damage was one pixel too narrow on purpose, it found 36 to 51 wrong pixels.

## What is still open

- Power is not measured. That needs root for the counters of the processor, or a laptop that runs on its battery.
- Everything ran on one machine, with an Intel GPU and Hyprland 0.57.2.
- On Sway, `direct` works, with and without the GPU and at a scale of 1.5. It saves a quarter of the CPU time there (114
  instead of 152), and nothing on the GPU: Sway joins more than 20 rectangles into one big box. Other compositors were
  not tried.
- `direct` does not recover when the GPU is reset.
- Not built: swirls behind a fast pointer, gusts with calm spells in between, snow blown off the crests.

## Files

- `research/`: nine reports on the literature, `SYNTHESIS.md` with the recipes that came out of them, and `MEASURED.md`
  with what was known at that point. Some reports contain mistakes, and the synthesis lists them. A tenth report, on
  other snow programs, is not included, because it quotes their code.
- `../examples/direct`: the renderer. `wayland.rs` has the surfaces and the damage, `gpu.rs` and `raster.rs` the two
  ways to draw, `pile.rs` the look of the piles.
- `../examples/look`: pictures and timings without a compositor.
- `../examples/lab`: reproduces the black lines in piles of v1.0.5.
