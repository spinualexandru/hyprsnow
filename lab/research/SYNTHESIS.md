# Falling snow: what to build next

Reports are cited as [01]..[10]. Report [10], on other snow programs, is not in the repository, because it quotes their code. **[checked]** means I re-derived or simulated it for this document. **[guess]** means a starting value to tune by eye. Units are logical px, seconds, and 4 px columns unless stated. `MEASURED.md` outranks every report.

## 1. The short version

1. The sprites and the motion give the snow away, not the physics. Replace six-armed stars with lumpy clusters, and make everything tilt in 3D as it falls. A falling flake is redrawn almost every frame anyway, so this costs no extra damage.
2. Today's wind has real sources and sinks, and they clump the snow visibly. A stream function of the same strength removes most of that for the same CPU **[checked]**.
3. Piles need two slopes (start at 45°, stop at 32°) and a solver that moves snow over long strides. A 300 px cliff then settles in about 2 s instead of over a minute **[checked]**.
4. The pointer should move snow, not delete it: push it ahead, and let the surplus fall as clumps that carry the exact area.
5. Shade piles with horizon light and a cool outline. The outline is what makes snow visible on a white window.
6. With user images, draw the pile out of those images, placed by a hash. No extra state is needed.
7. Largest saving left: do not draw when nobody is looking. Next: redraw a flake after 1.0-1.5 px of movement instead of 0.75.
8. Skip GPU pipelines, fluid solvers, crystal growth models, full-screen layers and air flowing around windows.

## 2. Ranked ideas

Ordered by visible gain per unit of damage and effort. Effort is code size: S under 80 lines, M 80-250, L more.

| # | Idea | Visible effect | Damage cost | Effort | Confidence | Reports |
|---|---|---|---|---|---|---|
| 1 | 3D tilt and tumble (recipe A) | Petals stop being stickers, snow stops being discs | none, about -40 % sprite area for petals | M | high | 04 08 09 10 |
| 2 | Lumpy sprites with a cool outline (B) | No clip-art stars; flakes show on white | +2 px per flake edge | S | high | 08 09 |
| 3 | Stream-function wind (C) | Even snowfall, coherent swirls | none | S | high | 05 10 |
| 4 | Two-slope strided pile solver (D) | Snow stands, then slides; small slips off window edges | only while sliding | M | high | 02 03 10 |
| 5 | Pointer digging that conserves snow (E) | Trench, bow wave, falling lumps | while digging | M | high | 03 10 |
| 6 | Piles made of the user's images (F) | Petal drifts look like petals | none when still | M | high | 08 09 10 |
| 7 | Horizon light, depth colour, outline (G) | Soft, solid snow on any background | none when still | M | high | 08 01 |
| 8 | Piles ride slow drags and shed on fast ones (H) | The behaviour users praise most | while moving | S | medium | 10 |
| 9 | Pointer wake (swirls behind a fast pointer) | Flakes curl after the pointer | none | S | medium | 05 |
| 10 | Stronger, rarer gusts with a calm between | The scene breathes | none | S | medium | 05 10 |
| 11 | Snow blown off crests in gusts | Wisps from piles | small | S | medium | 02 10 |
| 12 | Rationed glints, brighter near the pointer | Quiet sparkle | one 32 px band each | S | medium | 08 |

### Where the reports disagree, and what I chose

| Question | Choice | Why |
|---|---|---|
| Real speed or slow motion? | Neither. Keep the **ratios** and let `speed_min`/`speed_max` set the pace | The eye judges tumbles per distance fallen, drift per fall, and how much speed varies. Real speed on a screen would be a blizzard |
| Do big flakes fall faster? | Slightly | Measured size exponent is about .16, with ±30-50 % scatter [04]. Today's strong link is a parallax cue, so keep it and raise the scatter |
| Do snowflakes tumble? | Discs and petals do. Clusters mostly rock while falling nearly straight | Field data on aggregates [04] |
| How steep does snow stand? | Start 45°, stop 32° | Measured repose is 25-42° [02]. Vertical walls [03] are right for packed snow, but here they look like a bug |
| Damage tiles of 8-16 px and at most 20 rectangles [07], or bands? | 32 px bands | MEASURED. The 20-rectangle limit does matter on wlroots (section 4) |
| How to melt? | Mostly proportional, with a fixed part | A purely fixed rate is more physical [02], but at `intensity` 1 it would exceed growth and nothing would ever settle **[checked]** |
| Petal gradient | Pink base, near-white tip [08] | 08 sampled photographs; 09's section 2.6 has it reversed |
| Petal speed | Same as snow | 09 says .3-.6x, 04 says as fast or faster. The user's speed options decide |

## 3. Prototype recipes

Suggested order: B, C, A, D, E, G, F, H.

### A. Flake motion with real 3D tilt

**Idea.** Each flake is a thin plate turning about a horizontal axis. One angle drives its outline, its sideways glide and its fall speed, so the three always agree. This replaces `flutter`, the `cos(2*swing)` speed term, `lean` and the constant spin.

**State** (replaces `sway`, `sway_rate`, `spin`):

```rust
theta_phase: f32, // rad, advances at omega
omega: f32,       // rad/s, signed
yaw: f32,         // rad, direction of the turning axis; 0 = axis lies along the screen
chi: f32,         // rad, texture angle on the plate (today's `rotation`)
tumbles: bool,    // full turns, or rocking
theta_max: f32,   // rad, rocking amplitude
thick: f32,       // thickness / width
```

| | snow | petals and other images | source |
|---|---|---|---|
| mode | rocks | 60 % tumble, 40 % rock | [04]; share is a guess |
| `St` | .05 | .16 | discs .03-.06; cards 1/(2π) [04] |
| `theta_max` | .25-.6 | .5-.9 | field tilt medians 28-40° [04] |
| `yaw` | any | ±(.3..1.1) | guess; keeps the face visible |
| `thick` | .65 | .20 | aspect .65-.74 [09]; petal curl is a guess |
| `inertia`, s | today's .25-.7 | .15-.25 | guess; petals are light |

Frequency: `f = clamp(St * fall / L, 0.12, 0.7)` Hz with `L = 2 * radius`; `omega = ±2π f * range(0.75, 1.3)`. Snow at 50 px/s and 8 px wide rocks at .31 Hz. A 16 px petal turns at .5 Hz. The .7 Hz cap is for calm **[guess]**; without it, small petals would spin at over 1 Hz.

**Update, per frame:**

```text
theta_phase += omega * dt
theta = tumbles ? theta_phase : theta_max * sin(theta_phase)

# the plate's normal; screen y points down, z points at the viewer
nx =  sin(yaw) * sin(theta)
ny = -cos(theta)
nz = -cos(yaw) * sin(theta)

glide = K * fall * (drift / 20) * nx * -ny          # K = 0.8
if tumbles: glide += 0.2 * fall * (drift / 20) * sin(yaw) * sign(omega)
mean  = tumbles ? 0.5 : 1 - 0.5 * sin(theta_max)^2
target_vx = wind.x * parallax + glide
target_vy = fall * (1 + 0.5 * (mean - ny*ny)) + wind.y * parallax
v += (target - v) * (1 - exp(-dt / inertia))
```

`nx * -ny` is the sideways part of the pressure on a tilted plate. The `mean` term keeps the average fall speed at `fall`, so the user's options stay honest. `drift` keeps its meaning, with 20 as neutral.

**Drawing.** `Placement` can only rotate and then squash. Give it a 2x2 matrix instead, mapping sprite to screen:

```text
P = | cos(yaw)  -cos(theta) * sin(yaw) |
    |    0            -sin(theta)      |
q = sqrt(nz^2 + thick^2 * (1 - nz^2))   # apparent width of a plate this thick
g = image ? sign(nz) * q : q            # images show their back; snow has none
s = hypot(nx, ny)
if s > 1e-4:
    m = (nx, ny) / s
    k = (sin(yaw), cos(theta) * cos(yaw)) / s
    P += (nz - g) * outer(m, k)
M = P * rotation(chi)
```

M has singular values 1 and q, and determinant g, so it can always be inverted **[checked, error 1e-15]**. The rasteriser steps through the texture with `inverse(M) * size / (2 * half)`. The bounding box half-width is `half * hypot(M00, M01)` for round shapes and `half * (|M00| + |M01|)` for square images; use row 1 for the height. In `resembles`, replace the rotation test with `max |ΔM| * half < still`.

For images, draw the back (`nz > 0`) at 92 % brightness, and add up to 12 % edge-on **[guess]**. Do not also lower alpha with the angle: the area already shrinks. Precompute sines per flake once per step.

**Stability.** The angle is a direct function of the phase and velocities use exact exponentials. Results at 30 and 144 fps agree to two digits **[checked]**. Clamp `dt` to .1 s.

**Cost.** About 8 trigonometric calls per flake, well under .1 ms for 296 flakes. While falling, damage does not rise, because 30-80 px/s already forces a redraw every one or two frames.

**When it is right.** Petals show face, sliver, back, sliver, and slide towards the side they lean to. Sideways speed peaks at .2-.3 of fall speed, and fall speed varies by ±13-16 % for tumblers **[checked]**. Snow only breathes in width. If you notice the rocking on snow, halve `theta_max`.

**Test.** For random angles, the singular values of M are 1 and q. After 60 s without wind, mean `vy / fall` is 1 ± .02, and peak `|vx| / fall` is below .5. Repeat at 30 and 144 fps.

**Sources.** Tumbling cards https://softmath.seas.harvard.edu/wp-content/uploads/2019/10/pre2000-05.pdf · Discs in air https://doi.org/10.1017/jfm.2023.209 · Field aggregates https://arxiv.org/abs/2406.08737

### B. Flake sprites

**Why.** Today 65 % of flakes with radius of at least 3 px are perfect stars. In free-fall photographs, six-fold forms appear "only very rarely" [09].

**Mix [guess, after 09].**

| Radius | cluster | round dot | soft dot | star |
|---|---|---|---|---|
| under 3 px | 40 % | 30 % | 30 % | 0 |
| 3-6 px | 70 % | 15 % | 15 % | 0 |
| over 6 px | 80 % | 10 % | 5 % | 5 % |

Keep the bokeh discs. The `crystals` option then means "allow stars" and could default to off.

**Cluster sprite**, 8 variants, built at start-up:

```text
n = 3..4 for the 12 and 24 px levels, 5..8 for 48 and 96
lobe 0 at (0,0), radius range(.30, .45)
repeat until n lobes:
    pick an existing lobe a;  r = range(.14, .40)
    distance = range(.55, .85) * max(a.r, r) + .25 * min(a.r, r)
    place it at a.pos + distance * (random direction)
centre on the r²-weighted mean; scale so that everything fits radius 1
coverage(p) = 1 - Π (1 - .8 * smoothstep(0, 1, (1 - |p - c| / r) / .7))
reject unless sqrt(λmin / λmax) of the alpha > .5 mask is within .62-.90
```

The heavy overlap matters. My first attempt with lobes that barely touched looked like a molecule model. This version averages an aspect of .73 **[checked]**, against .71 measured. It is less lacy than real aggregates, but at 4-10 px across the holes would be under a pixel. Skip [09]'s arms-and-gaps generator unless someone raises `size_max` past 12.

**Outline.** White on white is invisible. Bake two tones into a premultiplied colour sprite: the core `#F7FAFE` multiplied by the user's `color`, over a skirt of `#7086A6` at alpha .28. The skirt is the sprite's **own coverage blurred** by about 1.2 px at drawn size and widened by 1.5 px **[guess]**. A round skirt looks like a bubble. On white the skirt gives (215,221,230), on black (31,38,46) **[checked]**. For user images use mauve `#96808E` at .22, or `color * .55`.

**Small flakes.** Never draw a radius below .8 px. Draw .8 and multiply alpha by `(r / .8)²`, or it flickers between pixels.

**Skip motion blur.** At 80 px/s and a 1/48 s shutter, the streak is 1.7 px.

**User images, once at load.** Limit to 4096 px a side and 128 MB decoded. Trim where alpha ≤ 8. Premultiply **first**, then box-filter to 96, 48, 24 and 12. (The colour bleeding in [09] is only needed for iced's straight alpha.) Keep the mean colour for recipe F. For long images (eccentricity above .3), turn the main axis upright using `½ atan2(2μ11, μ20 - μ02)`.

**Built-in petal**, if wanted. Outline: `M0,0 C-15,-15 -20,-35 -5,-40 L0,-34 L5,-40 C20,-35 15,-15 0,0`. Colour from base to tip: `mix(#CE8B84, #FBF4F6, smoothstep(0, .55, t))`; back tip `#F0D7DA`.

**Cost.** None at run time; a few ms at start. The skirt adds about 2 px to each box, so roughly +15 % sprite area. Bands already round height up to 32 px, so real damage rises less.

**Test.** For every variant: aspect in range, border texels zero. Composite a 3 px flake on white and on black: the strongest channel change must exceed 20/255 on both.

**Sources.** Snowflake photographs https://amt.copernicus.org/articles/5/2625/2012/ · Aggregate geometry https://tellusjournal.org/articles/10.16993/tellus.4127 · Petal path https://nekonote-tools.com/image/cherry-blossom/doc/

### C. Wind without sources or sinks

**Why.** Two independent noises for x and y diverge as strongly as they rotate (.078/s each). Flakes gather in some places and leave holes in others. I dropped tracers through 1600 px and measured density contrast (standard deviation / mean, counting noise removed) in 160 px cells over the lower half **[checked]**:

| Fall speed | today | stream function, same strength |
|---|---|---|
| 30 px/s | .92 | .20 |
| 50 px/s | .65 | .15 |
| 80 px/s | .43 | .10 |

**Recipe.** Make one scalar field and take its slopes. `noise3_grad` is `noise3` with the fade `t³(t(6t-15)+10)` and its derivative `30t²(1-t)²`, returning the slopes in x and y. It still needs only 8 lattice values.

```text
Lx = 360 px, Ly = 220 px, K = 0.3, A = 2336 px²/s
(ax, ay) = grad noise3(x/Lx,             y/Ly,             0.22 t)
(bx, by) = grad noise3(2.1 x/Lx + 17.3,  2.1 y/Ly + 5.9,   0.40 t + 9)
wx +=  turbulence * A * (ay + 2.1 K by) / Ly
wy += -turbulence * A * (ax + 2.1 K bx) / Lx
```

A is chosen so that typical speeds match today's exactly: 9.6 px/s sideways and 5.9 px/s vertically, with rare peaks of 56 and 34 **[checked]**. The unequal lengths keep the sideways bias. Lx, Ly, K and the time rates are **[guess]**. The new eddies turn about three times as fast as today's (.25/s against .078/s); lower K to .15 if that looks busy. Keep global coordinates so monitors agree.

**Gusts.** Keep today's gust term. It varies so slowly in x that its divergence is negligible. For idea 10, use quiet spells of 15-40 s and gusts of 3-6 s **[guess, from 05]**.

**Pointer wake (idea 9).** While the pointer moves faster than 300 px/s, drop a pair of opposite vortices every 80 ms, 14 px to either side of its path. Each adds `v = Γ/(2π) * perp(r) / (|r|² + rc²)`, with `rc = 18 px`, fading as `exp(-age / .5 s)`. The peak speed is `Γ / (4π rc)`, so `Γ = 4π * rc * .15 * pointer_speed`. Keep at most 32. All sizes are **[guess]**.

**Stability.** Plain Euler is enough. Its area error per step is about (.25/60)², or 3 % over a 30 s fall. The midpoint step advised in [05] is not needed.

**Cost.** 73 ns per sample, about 22 µs per frame for 296 flakes **[checked]**. Do not optimise it.

**Test.** Central differences of the field at 1000 points give a divergence below 1 % of the curl. RMS speeds stay within 5 % of 9.6 and 5.9.

**Sources.** Curl noise https://www.cs.ubc.ca/~rbridson/docs/bridson-siggraph2007-curlnoise.pdf · Euler drift https://www.mysimulator.uk/articles/curl-noise-divergence-free-particle-euler-drift/ · Vorticles in a game https://www.gamedeveloper.com/design/using-vorticles-to-simulate-wind-in-i-ghost-of-tsushima-i-

### D. Pile solver: stands, then slides

**Why today's is slow.** Moving snow only between neighbours is diffusion: time grows with the square of the distance. Today a 60 px cliff takes 5.4 s and a 300 px one over 60 s **[checked]**. A neighbour-based rolling-layer model in the style of [03] also needed about 15 s for 300 px. The cure is to compare columns up to 32 apart as well.

**State.** Add `awake: Vec<f32>` (seconds left) and `run: Vec<u16>` (number of the open stretch a column belongs to). Constants per column:

```text
START  = 4.0 px   # 45°, slope 1.0
STOP   = 2.5 px   # 32°, slope .62
LIP    = 2.5 px   # height the last column may keep at a drop [guess]
TAU    = 0.10 s   # slide time; .05 is snappy, .2 is syrup [guess]
HOLD   = 0.15 s   # a column stays awake this long after moving [guess]
SUBSTEP = 1/120 s
```

**Substep:**

```text
wake both columns of every edge with |h[i] - h[i+1]| > START
wake the end column of a run at a drop if h > LIP + START
if nothing is awake: return
r = 0.25 * (1 - exp(-SUBSTEP / TAU))
for k in [32, 16, 8, 4, 2, 1]:
    # read all of h, then write (a delta buffer), so order does not matter
    for i in 0 .. n-k, if run[i] == run[i+k] and (awake[i] or awake[i+k]):
        d = h[i] - h[i+k]
        move = r * max(|d| - STOP * k, 0) * sign(d)
        h[i] -= move;  h[i+k] += move
for each awake column at distance j < 32 from a drop (not from a wall):
    out = 2 * r * max(h - LIP - STOP * j, 0)
    h -= out;  shed += out * BIN
columns that changed by > .01 px: awake = HOLD; their neighbours: at least HOLD / 2
others: awake -= SUBSTEP
```

Run it from an accumulator, at most 8 substeps per frame; drop the rest. If the slope between two distant columns averages more than STOP, snow between them must slide, so long strides are not cheating. They only skip the intermediate steps.

**Why it is safe.** Each column gives at most `r` of a height difference per side, so never more than half its height, and heights stay positive. In 200 random piles up to 300 px, total snow was conserved to 4e-16 and no slope above START remained **[checked]**.

| Cliff | until below START | until still |
|---|---|---|
| 18 px | .22 s | .63 s |
| 60 px | .25 s | .78 s |
| 300 px | .33 s | 2.3 s |

(With `TAU` .05: .47, .53 and 1.5 s until still.)

**Around it.**

- *Creep.* Keep the slow smoothing, but as one order-free pass that moves `.24 * dt` of each neighbour difference. It rounds old trenches over tens of seconds.
- *Clumps.* When `shed` reaches a clump's area, emit it at the edge at 10-35 px/s outwards. A clump's area must equal `π r²`. When it lands, deposit all of it: no `.6`, no `room`, landing chance 1.
- *Landing flakes.* They may keep `room` and `.6`, since they are the inflow you tune.
- *Melting.* `dh = -(h + .15 * max_height) / melt_time * dt`. Thin patches now disappear in finite time, and `intensity` 1 still accumulates about 4.7 px on the ground, against 5.7 today **[checked]**. Multiply by a fixed noise of .7-1.3 over 60 px so that snow melts into patches **[guess]**.

**Cost.** A 2560 px ground is 640 columns: about 8000 simple operations per frame while awake. In a 10-minute run of a growing 400 px window pile, it was awake 1.5 % of the time.

**When it is right.** That same run slipped off its edges 12 times, about two clumps each **[checked]**. The window edge sheds a little snow every so often, on its own. A heap with slope .8 stands still until you poke it, then collapses.

**Tests.** Total snow plus `shed` is constant without growth or melting. A .8 slope does not move in 2 s, but does after a notch is cut. An 18 px cliff is still within 1 s. Running at 30 and 144 fps gives the same final shape within .5 px.

**Sources.** Snow repose angles https://doi.org/10.1017/jog.2020.36 · Two-layer sandpiles https://arxiv.org/abs/1512.09066

### E. Digging that moves the snow

**Why.** Today every column in reach loses a share of its height per second, whatever the pointer's height. That leaves vertical walls and depends on frame rate.

**Recipe.** Treat the pointer as a disc of radius `R = 10 px` **[guess]**. Each frame it sweeps the segment from its last position to this one. For a mostly level sweep, take the pointer's height above the ledge at its closest approach to each column:

```text
d = distance in x from the column to the segment (0 inside it)
if d < R: h_new = min(h, max(pointer_height - sqrt(R² - d²), 0))
A = Σ (h - h_new) * BIN                       # px² of snow set free

speed = |pointer velocity|,  vx = its x part
flung = clamp((speed - 300) / 900, 0, .6) * A
pushed = A - flung
ahead  = clamp(.5 + vx / 60, 0, 1)            # share going right
```

Spread `pushed * ahead` over the 24 px beyond the right edge of the swath, with weight falling linearly to zero, and the rest likewise on the left. **Cap the bow wave**: no column may rise more than 14 px above its average height before the sweep **[guess]**. Whatever does not fit is added to `flung`. That is snow rolling over the front of the ledge. Without the cap the wave grew to 78 px, and splitting snow evenly filled the trench behind the pointer **[checked]**.

Turn `flung` into clumps:

- area `16 * exp(range(-.7, 1.4))` px², so radii of 1.6-4.5 px;
- if more than 40 would appear in one frame, scale the areas up, not the count: a few big things cost less damage than many small ones;
- velocity `.5 * pointer velocity`, plus ±40 px/s sideways and 40-120 px/s upwards **[guess]**;
- gravity 900 px/s², up to today's 170-260 px/s fall speed. This gives a visible arc; today's exponential approach does not.

Wake the touched columns, and recipe D does the rest. If the debris list is full, put the area back into the bow wave rather than losing it. Drop the 80 px/s threshold: a slow pointer should push too. Break the segment if the pointer jumps more than 400 px in a frame.

**Stability.** The cut is pure geometry. The freed volume agreed within 1.5 % between 30 and 144 fps for speeds of 100-800 px/s, and the total was exact **[checked]**.

**Cost.** Redraws only the pile's changed columns, plus the clumps.

**When it is right.** A shallow pass leaves a shallow groove. A deep pass leaves a trench whose walls slump to a slope within half a second, with a wave ahead of the pointer and lumps dropping off the window.

**Test.** Sweep 400 px through an 18 px pile at 30, 60 and 144 fps: pile + clumps + `shed` is constant to 1e-4, floor height is equal within .5 px, and no column exceeds the cap.

**Sources.** Displaced sand and snow https://arxiv.org/abs/2302.08683 · Footprints with raised rims https://doi.org/10.3389/frvir.2022.801856

### F. Piles made of the user's own images

**Idea.** The height row still decides *where* the pile is. The picture is made of stamped images at fixed, hashed places. Growing reveals more of them, digging hides them, and nothing has to be stored.

```text
L = median drawn length of a flake image (2 * radius)
dx = .42 L,  dy = .32 L                          # [guess], gives full cover
backing: fill with (mean colour)^2.2 * .95, fading in 3-5 px below the surface
for row in 0.. (bottom to top), for i in 0..:
    hash (pile key, row, i) → u1..u8
    x = (i + ±.4 + (row odd ? .5 : 0)) * dx
    y = (row + ±.35) * dy                        # height above the ledge
    o = clamp((h(x) - y) / 2, 0, 1);  skip if 0  # fades in over 2 px of growth
    angle  = surface angle + normal(0, .35 rad)
    M = rot(angle) * diag(1, range(.35, .75)) * rot(random)
    size   = L * range(.8, 1.1);  image = random of the user's images
    depth  = clamp((h(x) - y) / 16, 0, 1)
    colour = mix(c, c * c, .75 * depth)          # deeper gets richer, not greyer
    stamp at (x, ledge - y - .12 L) with opacity o
```

Squaring the colour stands in for light passing through several petals. Multiplying by grey, my first attempt, looked like dirty paper, and without the backing the desktop showed through the gaps **[checked by rendering]**.

Hash on the column index from the pile's left end, so that a pile that moves keeps its pattern. When an image flake lands, let it rest for 1.8 s as now: the fade hides the swap. For petals use `START = 5`, `STOP = 3`, half the snow's `pile_height` and no glints **[guess]**: petals interlock, but real drifts are thin. Clumps from such a pile are single tumbling images with `A = .6 L²`.

**Cost.** About .8 stamps per px of width at 14-20 px height with L = 13, so about 2100 for a 2560 px ground, or roughly 200 000 texels: on the order of a millisecond **[estimate]**. Redraw only changed columns, widened by L, at most 4 times per second. While digging, redraw only the dug part each frame.

**When it is right.** You can pick out single petals on the top edge, and it glows pinker inside. It works for leaves or ash without changes.

**Test.** Drawing twice gives identical pixels. Raising all heights by 1 px changes no pixel more than `L + 4` px below the surface. With pink images, the mean pile colour is within 25 % of the images' mean hue.

**Sources.** Petal colours were sampled from photographs in [08]. Prior art for the idea (GPL, do not copy code): https://github.com/tak0dan/windfall

### G. Pile shape and light

Piles live in cached pictures, so detail is free until they change.

**Shape.** Smooth the heights with `[1 2 3 2 1]/9` per **pixel**, after linear interpolation. Add two octaves of fixed relief, `±.35 px` at 11 px and `±.2 px` at 3 px, scaled by `min(h / 4, 1)` **[guess, after 10]**. Do not use Catmull-Rom as [06] suggests: it overshoots and can dip below the ledge. Edge coverage uses the distance along the normal, `g = (surface - y) / sqrt(1 + slope²)`, as `smoothstep(-.8, .8, g)`.

**Light, per column**, from a sun at upper left, elevation 40° (`Lx = -.77, Ly = .64`):

```text
# highest horizon to the left; mirror for the right
stack = []
for i in 0..n:
    while len >= 2 and (b-a) * (h[i]-h[b]) - (h[b]-h[a]) * (i-b) >= 0: pop   # a, b = last two
    aL[i] = atan2(h[top] - h[i], (i - top) * 4)
    push i

sky   = clamp(1 - .5 * (sin(max(aL,0)) + sin(max(aR,0))), 0, 1)
sun   = 1 - smoothstep(.70 - .06, .70 + .06, aL)               # radians
wrap  = clamp((n·L + .35) / 1.35, 0, 1) / .735                 # flat ground = 1
S     = min(sun * wrap, 1)
Amb   = max(sky * (.55 + .45 * ny), .18 + .25 * (1 - sky))
```

The horizon sweep takes linear time and matches brute force exactly **[checked]**.

**Per pixel**, at depth `d` px below the surface, in linear light:

```text
b = clamp(d / 12, 0, 1)
S', Amb' = mix(column value, value blurred over ±36 px, b)
t = clamp(d / D, 0, 1),   D = clamp(.35 * tallest, 12, 40)
s = S' * (1 - .35 t)
rgb = LIT * s + mix(SHADE, DEEP, .25 + .45 t) * Amb' * (1 - .45 s) * .9
rgb *= 1 ± .025 fixed grain
LIT #F7FAFE,  SHADE #7BA1DA,  DEEP #5C88CC   (convert to linear, encode at the end)
```

The blur with depth is my addition. Without it every crest casts a vertical crease down to the ledge **[checked by rendering]**. Multiply LIT, SHADE and DEEP by the user's `color`.

**Outline.** Under the pile, draw `#7086A6` at alpha `.28 * clamp(1 + g / 2.5, 0, 1)` outside the edge. On white this is all that marks sunlit snow. Dither the final 8 bits with a fixed 4x4 Bayer pattern.

**Thin snow.** Fade opacity with `min(h / 1.5, 1)`, so new snow appears as a dusting, not as a line.

**Glints (idea 12).** A fixed site every 60-90 px, brightness `max(0, sin(2πt/T))^8`, `T` = 4-9 s, radius 1-1.4 px. At most 3 lit per monitor. Each lit one costs a damage rectangle every frame, so step its brightness at 20 Hz.

**Cost.** Most is the per-pixel part: 2560 x 20 px is 51 000 pixels, about 1 ms at 20 ns each **[estimate]**. Shade only changed columns ± 36 px.

**When it is right.** White on top, faintly blue below, shadow on the far side of each heap, no visible column structure, and a quiet grey line on white windows.

**Test.** Horizons equal brute force on 1000 random rows. On a smooth bump, neighbouring pixels in a row differ by less than 6/255 with grain off. On pure white, every surface column has a pixel at least 15/255 darker than white.

**Sources.** Linear-time horizons https://doi.org/10.1111/j.1467-8659.2009.01642.x · Snow reflects almost evenly https://acp.copernicus.org/articles/10/2507/2010/ · Dithering https://surma.dev/things/ditherpunk/

### H. Snow that rides its window

Today any move over 1.5 px drops the entire pile. Users praise overlays that follow slow drags and shed on fast ones [10].

```text
at each geometry update, with move (dx, dy) over the time since the last one:
jump = |move|;  speed = jump / elapsed
if jump > 60 px in one update: drop everything (as now)    # a tiling change
lose = clamp((speed - 250) / 900, 0, 1)
remove lose * h from every column and emit it as clumps, thrown at -.3 * velocity
shift the rest with the window; wake every column
```

All four numbers are **[guess]**. A pile that changes width keeps the columns that still fit, and the cut ones fall. The risk is lag: window positions arrive later than the window moves, so the pile may trail it. While a window moves, poll at the frame rate, and fade the pile to 60 % if it still trails.

**Test.** Moving 300 px in 3 s keeps more than 95 % of the snow; in .2 s it keeps none. Snow lost equals clump area.

**Source.** https://github.com/C1H4N/Snowtop

## 4. More performance beyond Prototype A

In order of expected gain. The percentages are damage relative to redrawing every flake at 60 fps, from my model of 296 flakes with 32 px bands and 64 px gaps. For the .75 px setting the model says 85 % where you measured about 90 %, so treat the numbers as ± 10 %.

1. **Stop when nobody is looking: 100 % while it lasts.** Fullscreen already fades out and stops. Add a locked session, displays off, and no input for 3 minutes **[guess]** through `ext-idle-notify-v1`. Fade over .6 s, detach the buffer and **stop asking for frame callbacks**: they keep coming for hidden surfaces on some compositors [07]. Panel self refresh needs at least 6 quiet frames (100 ms at 60 Hz) [07], so slowing to 15 fps does not save display power. Stopping does.
2. **Redraw a flake less often.** Raise `still`:

   | Setting | damaged area | rectangles |
   |---|---|---|
   | .75 px (now) | 85 % | 88 % |
   | 1.0 px | 66 % | 70 % |
   | 1.5 px | 44 % | 49 % |
   | 30 fps for everything | 52 % | 51 % |

   1.5 px beats 30 fps and lets fast flakes stay smooth. Whether slow ones visibly step is open question 1. On battery, use 1.5 px or 30 fps.
3. **Far flakes at half rate:** 65 %, combined with .75 px. Small, dim flakes hide the steps best. Use this if a global 1.5 px looks jerky.
4. **Fewer, larger things.** Near `intensity` 3, dropping the smallest 20 % of flakes is hard to see and saves close to 20 % of rectangles, because small flakes also cost a full 32 px band.
5. **Sleep the piles.** `update_piles` redraws every picture 4 times a second, even without change. Ask `piles_drifted` first, and compare pictures per band: `difference` returns one box, so one flake at each end of the ground marks the full width. This is about 2 % of damage today, but it is all that is left when no flakes are in view.
6. **Other compositors.** wlroots replaces more than 20 damage rectangles by their bounding box, and KWin was reported to do so for `wl_shm` uploads from 3 rectangles on [07]. Prototype A's gain may vanish there. For Sway, fall back to at most 20 rectangles by raising the join gap until the count fits, then prefer 30 fps over more precise damage.
7. **Leave alone:** particle maths, noise, SIMD, an EGL path, a GPU pile. None is the bottleneck.

## 5. Rejected

- **Scrolling far-field tiles or a snow shader:** damages the whole screen every frame.
- **Custom wgpu pipeline, instancing, heightfield shader, MSAA:** the CPU rasteriser already won.
- **Air flowing around windows:** with a steady breeze, Bridson's ramp makes strong jets at the edges, and 88 % of flakes pass in front of windows anyway.
- **Stable fluids, lattice Boltzmann, panel methods:** much code for swirls that a formula provides.
- **Falling-sand grid, MPM, position-based grains:** a height row covers every surface we have.
- **ADMM slope projection:** 100-150 iterations for what six strides do.
- **Two-layer rolling snow:** nicer in theory, but about 7x slower to settle a 300 px cliff, and more state.
- **Vertical snow walls from cohesion:** correct for packed snow, looks like today's bug.
- **Overhanging cornices:** needs geometry beyond a height row; the lip gives most of the look.
- **Reiter or Gravner-Griffeath crystals:** pretty stars, which real snowfall hardly shows.
- **Glint models with microfacet counting:** they solve a camera problem we do not have.
- **Physical motion blur and depth of field:** streaks under 2 px; bokeh sprites already exist.
- **Midpoint or higher-order integration, sine tables:** error and cost are already negligible.
- **HDR, additive blending:** the compositor only offers source-over.
- **Fog, haze, screen tints:** full-screen damage.

## 6. Open questions

1. **How far may a flake jump?** Show `still` = .75, 1.0, 1.5 and 2.0 side by side at 60 and 144 Hz, blind. Take the largest value nobody picks as jerky.
2. **Does tumbling distract from work?** Run recipe A for a day each with frequency caps of .4, .7 and 1.0 Hz. If you catch yourself watching a petal, lower the cap.
3. **Is clumped wind visible at 296 flakes?** With so few, chance alone gives about 50 % variation per 160 px cell. Compare the old and new wind blind, at `intensity` 3 and 8. The effect should be clearer at 8.
4. **Do bands help on Sway and KWin?** Repeat the MEASURED table there with 390, 20 and 2 rectangles.
5. **Does the outline look dirty?** Screenshot over a white editor, a photo and a dark terminal at scale 1, 1.25, 1.5 and 2, with skirt alphas .18, .28 and .38.
6. **How late are window positions?** Film a slow drag at 240 fps and count the frames between window and pile. Above 3 frames, recipe H needs the fade.
7. **Does stopping save battery?** Log `energy_now` for 15 minutes each: no overlay, Prototype A, `still` 1.5, and stopped. GPU cycles are only a stand-in for watts.
8. **What do hundreds of petal stamps cost while digging?** Time recipe F on a 2560 px ground during a continuous sweep. If the dirty part takes over 2 ms, draw petals at half the density until the pointer rests.
