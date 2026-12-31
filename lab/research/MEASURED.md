# What we have measured and built so far

> This is what the synthesis was based on. Two things turned out differently later, see `../README.md`:
>
> - The rasteriser on the processor does *not* beat OpenGL ES. Measured in cycles instead of percent, and with
>   Hyprland counted in, it costs far more, because Hyprland copies shared memory on every commit.
> - Bands of 64 pixels are better than bands of 32.

Machine: laptop, Intel iGPU, 2560x1600, Hyprland 0.57.2, isolated headless session. 60 fps, default settings (about 296
sprites on screen). These are measurements, and they outrank anything a report assumes.

## Where the cost is
- The client is cheap. Today (iced + wgpu): 4 % of a core, 0.7 % GPU, 30 MB.
- The compositor is not. It goes from 1-2 % GPU when idle to 28 % (empty desktop), 27 % (opaque windows) or 35-50 % (blurred
  windows), because every frame damages the whole screen and it has to compose everything again.
- Hyprland damages the full box of a *layer surface* on every commit, whatever `damage_buffer` says. It does respect the damage of
  a *subsurface*. With one tiny damage rectangle per frame on a subsurface the compositor stays at idle level (about 1 %), so a
  frame has no fixed cost worth mentioning. What costs is damaged area and the number of rectangles.
- Damage lives in pixman regions, which are cut into horizontal bands at every distinct y. 275 boxes at arbitrary heights become
  about 1500 rectangles, and each is a draw call for everything beneath it. Boxes aligned to 32 px rows but exact in x stay at
  about 390 rectangles with a third of the area of square 32 px tiles.

## Prototype A: a direct Wayland client without iced
Reuses the simulation. `wl_shm`, a hand-written CPU rasteriser, one buffer, a desynchronised subsurface, band-shaped damage.
Blurred windows (the worst case), GPU load of the compositor corrected for clock speed, in Mcycles/s:

| | compositor GPU | compositor CPU | client CPU | client GPU | client memory |
|---|---|---|---|---|---|
| no overlay | 15 | 1.5 % | | | |
| full damage | 615-635 | 3 % (today) | 4 % | 0.7 % | 30 MB |
| bands 32 px, join gaps under 64 px, all flakes redrawn | 124 | ~12-30 % | ~5 % | 0 | 11 MB |
| same, but a flake is only redrawn after moving 0.75 px | 114 | 11 % | 4 % | 0 | 11 MB |

So the GPU cost of the snow drops by about five times, and the price is some compositor CPU per rectangle.
An EGL version of the same client costs 9 % CPU and 20 MB, so for sparse snow the CPU rasteriser wins.

What this means for every idea:
- **The currency is damage**: how many rectangles, and how many pixels, change per frame. Particle maths is nearly free
  (stepping 296 flakes takes under 0.1 ms).
- **Static or slowly changing things are nearly free**, however elaborate they are. Piles are drawn per pixel on the CPU into their own
  image, at most 4 times per second or when they are disturbed, so rich shading (self-shadowing, ambient occlusion, grain) costs
  almost nothing.
- **A few big moving things are cheaper than many small ones** of the same total area.
- Everything that fills the screen every frame (fog, full-screen tints, scrolling layers) is out.

## The reported bug
Solved and tested: the wedge theory was right (91-100 % of the dark pixels lie in the predicted wedges). Shared corners and
snapped column borders give 0 dark pixels at scale 1, 1.25, 1.5 and 2, on wgpu and tiny-skia. Do not spend space on it.
