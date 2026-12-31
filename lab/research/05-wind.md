# Cheap, believable wind fields for a 2D snow overlay

Scope: a 2D side-view overlay, 150 flakes by default (cap 6000), 1080p, CPU simulation, ~1.1 ms/frame total CPU budget today (6–7 % of one core at 60 fps), windows are axis-aligned rectangles, pointer already pushes/drags air, wind is currently steady + 1D gusts + two independent 3D value-noise lookups per flake.

All costs below are for **one CPU core** unless stated. I mark numbers as **[measured]** (reported by a source), **[derived]** (my arithmetic from a source formula) or **[estimate]** (engineering judgement, no source measurement). Formulas are in screen pixels/seconds where relevant; convert units consistently.

---

## 1. Top findings (ranked)

### 1. Replace the two component noises with **one scalar streamfunction** and take its 2D curl

**What:** A divergence-free 2D velocity field needs only **one** scalar field, the streamfunction ψ:

```
v_x =  ∂ψ/∂y
v_y = -∂ψ/∂x
```

Then `∂v_x/∂x + ∂v_y/∂y = ψ_yx - ψ_xy = 0` identically. In 3D curl noise needs a 3-vector potential (three scalar noises, or a vector noise); in 2D one scalar is enough. That is also why DeWolf's 3D "cross product of two gradients" and bitangent noise save a gradient in 3D but have **nothing to save in 2D** [S1][S2][S3][S4].

**Why it matters here:** The present two independent 3D value noises per flake (`u = N1(x,y,t)`, `v = N2(x,y,t)`) are not divergence-free. There is no pressure projection or diffusion in the flake wind, so every sink is a permanent collecting point for the lifetime of that gust: flakes collect into streaks and leave holes. Bridson et al. explicitly write that Perlin-style vector fields "generally contain many sinks ('gutters' where particles accumulate) since they are not divergence-free" [S1]. One streamfunction gives the swirl without the gutters, and halves the number of scalar 3D noise evaluations (one ψ, not ψ for both components).

**Recipe (2D, time-varying with 3D value noise):**
Use a 3D scalar field `ψ(x,y,t)` only so that it evolves in time; take derivatives only in x and y. With grid spacing `h`, `u=x/h`, `v=y/h`, `w=t/T` (or `z`), `i=floor(u)`, `j=floor(v)`, `fx=u-i`, `fy=v-j`, four (in 2D) or eight (in 3D) corner hashes `H_ab`:

```
s(t)  = 6t^5 - 15t^4 + 10t^3          (quintic, C2)
s'(t) = 30t^2 (1-t)^2
A     = lerp(H00, H10, s(fx))
B     = lerp(H01, H11, s(fx))
ψ     = lerp(A, B, s(fy))

∂ψ/∂x = (s'(fx)/h) * lerp(H10-H00, H11-H01, s(fy))
∂ψ/∂y = (s'(fy)/h) * (B - A)

wind  = ( ∂ψ/∂y, -∂ψ/∂x )
```

For a 3D value noise used as time-varying ψ, first interpolate each of the four corner pairs along z: `C_ab = lerp(H_ab0, H_ab1, s(fz))`, then use the same four formulas with `C_ab`; the x/y derivatives do not need the z derivative. The result is divergence-free to float precision at every instant. Scale ψ to set speed: with feature length L, `|∇ψ| ~ O(A/L)`.

**Use Perlin/gradient noise for ψ, not value noise, if using one octave.** A value-noise streamfunction has `s'(0)=s'(1)=0`, so both derivatives vanish at **every lattice vertex**: the velocity field has a regular lattice of zero-speed stagnation points, spaced h. At 1920×1080 with h=200 px that is a visible grid of dead spots. Fix this either by:
- using 2–3 rotated/offset value-noise octaves (sum of streamfunctions is still exactly divergence-free; each octave's dead spots are filled by the others), or
- using gradient (Perlin) noise as ψ: at a lattice vertex the corner gradient is non-zero, so no stagnation grid. With corner gradients `g_ab`, offsets `d_ab=(fx-a,fy-b)`, `n_ab=g_ab·d_ab`, weights `w_a(u)`, derivative weights `dw_0=-s'(fx)`, `dw_1=s'(fx)`:

```
ψ_x/h = Σ_ab [ dw_a(u) w_b(v) n_ab + w_a(u) w_b(v) g_ab.x ]
ψ_y/h = Σ_ab [ w_a(u) dw_b(v) n_ab + w_a(u) w_b(v) g_ab.y ]
```

This is the same idea as the simplex-with-analytic-derivative code in bitangent noise (MIT) [S3][S4].

**Cost compared with today:** One 3D value lookup has 8 hashes, 3 fades and 7 lerps; today's two lookups have 16 hashes, 6 fades and 14 lerps. A single 3D streamfunction (even with analytic derivatives) is roughly half the corner work. Using published scalar CPU throughput as a proxy [S31]: FastNoiseLite 3D Value 64.13 M points/s = 15.6 ns, 3D Perlin 47.93 M points/s = 20.9 ns, so two 3D value lookups = 31.2 ns/flake and one 3D Perlin potential = 20.9 ns/flake (~33 % less). With FastNoise2 AVX2 [S32]: two 3D values = 4.0 ns/flake, one 3D Perlin = 3.8 ns, basically a wash; the win is realism. With 2D scrolling ψ (no time coordinate), one 2D Perlin is 10.8 ns scalar / 1.6 ns AVX2, ~2.4–2.9× cheaper. Total present wind cost is small: 150 flakes × 2 × 15.6 ns = **4.7 µs/frame** scalar (0.03 % of a 16.7 ms frame); cap 6000 flakes = **187 µs/frame** (~1.1 % of frame time) [derived from S31]. So replacing the noise is **not** the big performance win, but it is almost free and removes the clumping.

**Effort/risks:** Low–medium (one noise function with analytic gradient, or 2 octaves of a value-noise function). Analytic derivatives can be wrong at cell boundaries if fade derivatives are not C2; keep the `s'` factor and test divergence on a grid. Avoid central differences with a too-small epsilon: Bridson used `10^-4` of domain in single precision [S1], which costs 4 potential evaluations (and 4× the noise) if used per flake. Analytic gradient is cheaper and exact.

---

### 2. Wind around windows: the **Bridson streamfunction ramp + look-ahead lift + two-vortex wake** is the best value/cost

**What:** For axis-aligned window rectangles, pay for obstacles in three layers, all cheap:
1. **No-penetration** with a streamfunction ramp to zero at every window boundary. Bridson's method: if d(x) is distance to the nearest solid and d0 is the ramp width (normally the noise feature length L), replace ψ by `R(d/d0) ψ`, so ψ is constant (zero) on the solid boundary and the boundary is a streamline. The 2007 paper gives the exact quintic ramp and notes it applies in 2D; in 3D there is an extra normal-component trick [S1].
2. **Streaming over the top edge**: Ghost of Tsushima's wind does not solve flow around terrain; it samples several height-map points *in front* of each particle and adds upward velocity in advance so particles float over obstacles. The same trick on our rectangle SDF gives snow a visible lift over the top edge of a window before it reaches the wall [S20]. Use it sparingly (only within ~20–40 px, weight fading out).
3. **Sheltered lee and eddies**: add one counter-rotating **Lamb–Oseen vortex pair** behind each active window (or a tiny wake grid; see #4/#6). The ramp alone is inviscid and reversible: it streams around the window but does **not** create a calm zone or shed eddies. The pair supplies the lee recirculation and swirl. Put the two vortex centres just behind the downstream corners, separation b≈0.5–0.8×window height, core radius `r_c≈0.2–0.35 b`, circulations top `-Γ`, bottom `+Γ` for relative wind left→right. At mid-separation the pair induces reverse flow `≈ 2Γ/(πb)·(1-exp(-b²/(4r_c²)))`; Γ≈0.4–0.8·U·b gives roughly 0.2–0.4 U reversed recirculation [derived]. Cull by an axis-aligned box of radius ~3 b around the wake.

**Exact formula for the ramp and its derivative (2D):**
For point p outside a rectangle, nearest boundary point q, `d=|p-q|`, unit normal `n=(p-q)/d`; inside a rectangle use `d≤0`. Let `r=clamp(d/d0,0,1)`. Bridson's odd quintic on `[-1,1]`, restricted to d≥0:

```
R(r)  = (15/8) r - (10/8) r^3 + (3/8) r^5      (0≤r≤1)
R_d'(d) = (1/d0) * (15/8)(1 - 2r^2 + r^4) = (15/(8 d0))(1-r^2)^2
R=0 for d≤0; R=1, R_d'=0 for d≥d0
```

Then `ψ_c = R(d) ψ`, and with analytic ψ:

```
∇ψ_c = R ∇ψ + R_d'(d) ψ n
u_c  = ( ∂ψ_c/∂y, -∂ψ_c/∂x )
```

`R(0)=0` so ψ is constant along the boundary → zero normal velocity; `R(1)=1, R_d'(d0)=0` joins the far field smoothly. Note `R_d'(0)=15/(8d0)` is **non-zero**: this is an inviscid slip condition, so air (and flakes) can still slide along the window edge and stream over the top; if you want a dead no-slip layer, use the standard quintic smoothstep instead (`6r^5-15r^4+10r^3`, derivative zero at both ends), but flow will stall near edges.

For multiple windows, take the nearest rectangle distance/normal (or precompute a window SDF grid); set ψ=0 inside all rectangles. With closed rectangles, `d0≈L` (noise feature length) is the paper's recommendation [S1]. If windows are closer than `2 d0`, the ramps overlap and choke the gap; cap `d0` to ~0.5×window height or ~40–80 px.

**What it gives visibly:** flakes approach a window and bend around/over it instead of drifting through; with the lifted look-ahead they ride up and over the top edge; in the lee the vortex pair gives slower, reversing, swirling air. The pair is steady unless you animate it; to avoid a "painted-on" look, modulate Γ slightly with base wind and move/fade the pair when wind direction changes (or spawn moving vortices, #4).

**Cost per frame [estimate]:** per flake, nearest of N rectangles ~6–8 ops each + one sqrt; for 10 windows ~70–100 scalar ops, plus R/R' and a multiply-add on the gradient. At 150 flakes this is ~1–3 µs/frame; at 6000 flakes ~40–120 µs/frame, before culling. The wake pair adds two sqrt+exp kernels only inside each wake box; with 10 windows and 150 flakes typically <1–2 µs/frame; at 6000 flakes a few tens of µs. Look-ahead lift is 2–3 extra SDF samples only when near a window. Clearly cheaper and less code than a fluid solver.

**Risks:** the ramp's distance-field gradient jumps on the medial axis between closely spaced windows (velocity jump there); keep d0 small or smooth the SDF. A single vortex pair is not a real von Kármán street; it reads as a pair of lee eddies, which is usually enough at snow scale. Do not subtract the wake twice when the pointer/window wake grid is also active.

---

### 3. Cache the wind on a coarse **streamfunction grid**; interpolate in space and time, and only then take the curl

**What:** Evaluate one scalar ψ at a coarse grid (64×36 = 2304 nodes at 30 px cells; or 32×18 = 576 nodes at 60 px cells) every 0.125–0.25 s. Store two time slices and linearly interpolate ψ in time, bilinearly in space, then take the **analytic curl of the bilinear interpolant**. This is drastically cheaper per flake than a 3D noise lookup at high flake counts, and it is exactly discretely divergence-free at all times. It also gives a natural place to bake/reuse obstacle ramps and wakes.

**Formula (bilinear ψ → exact divergence-free velocity):**
Cell corners `ψ00,ψ10,ψ01,ψ11`, cell size `(dx,dy)`, fractional `fx,fy`:

```
v_x = ∂ψ/∂y = [ (1-fx)(ψ01-ψ00) + fx(ψ11-ψ10) ] / dy
v_y = -∂ψ/∂x = -[ (1-fy)(ψ10-ψ00) + fy(ψ11-ψ01) ] / dx
```

Normal velocity is continuous across cell edges; tangential velocity jumps across cell edges (piecewise linear derivative), which is the only artifact. Linear-in-time blending of two such ψ grids is still exactly divergence-free because it is a linear combination of streamfunctions.

**How coarse before it shows [estimate]:** cell size h compared to smallest eddy scale L. 64×36 (30 px) with L≈150–250 px is safe; 32×18 (60 px) with only 150 sparse flakes is probably acceptable, but with a dense 6000-flake field the tangential velocity jumps every 60 px show as grid-aligned shear bands, and corners of the grid become visible. If you want 32×18 with dense flakes, use bicubic ψ (16 nodes, C1 velocity, still exactly divergence-free analytically). No published perception threshold exists for snow; test by spawning a dense strip and looking for cell-periodic lines.

**Temporal update error [derived estimate]:** for a feature changing on timescale τ, piecewise-linear interpolation with step Δt has error ~ (Δt/τ)²/8 of amplitude; Δt=0.25 s, τ=1 s → ~0.8 %; Δt=0.5 s → ~3 %. 4–8 Hz updates are plenty. Because the grid changes only at update ticks, flakes see a slightly kinked acceleration every tick unless the time blend is smooth (it is: linear in ψ → smooth velocity in time between ticks, jumps in slope).

**Cost [derived]:** storing 64×36 ψ across two slices = 18 KB (fits L1/L2); 32×18 = 4.6 KB. Updating 64×36 at 4 Hz with one 3D Perlin potential (20.9 ns/node) costs 2304×20.9 ns = 48 µs per update, 3.2 µs/frame amortised; 32×18 at 4 Hz = 0.8 µs/frame. Per flake, 8 loads (two time slices × four corners) + ~15 flops ≈ a few ns, replacing 31 ns of two 3D value noises. Direct wind noise is small at 150 flakes (4.7 µs/frame), so the grid is not a huge win there; at 6000 flakes direct is 187 µs/frame, while a 64×36 4 Hz grid is ~3 µs/frame + maybe 30 µs of interpolation, a real saving.

**Why not just interpolation of velocity?** Bilinear interpolation of a velocity grid is not divergence-free across cells (it creates small sources/sinks); streamfunction interpolation + curl is. Store ψ, not (u,v), if you care about the no-clumping property.

**Even cheaper alternatives:**
- **Two precomputed tiling flow textures, scrolled at different speeds.** Precompute one or two periodic 2D vector fields (e.g. from periodic Fourier modes or a periodic ψ tile) once; sample bilinearly at `(x - s1 t, y)` and a second layer at `(x - s2 t, y)` with different scale/direction, sum. Since each layer is a pure translation of a fixed divergence-free field, the sum stays divergence-free in the continuum (bilinear resampling of velocity adds small numerical divergence; sampling a ψ tile and taking derivatives avoids it). God of War's static wind is itself a global vector sometimes fed by a scrolling noise texture [S16]. CPU cost is 2 bilinear fetches (8 loads) per flake. Tile repetition is the risk: a 256 px tile repeats 7.5× across 1920 px, so use a 512–1024 px tile or hide repetition with two layers at different speeds/scales and slow amplitude modulation. A 512² RG32F tile is 2 MB (L3, not L2), so random CPU lookups may cost more than arithmetic noise; 128² (128 KB, L2) is cache-friendly but visibly repetitive unless hidden.
- **Small sums of travelling sines (Fourier streamfunction).** With M modes:

```
ψ(x,y,t) = Σ_m A_m cos(k_mx x + k_my y - ω_m t + φ_m)
v_x = -Σ_m A_m k_my sin(θ_m),   v_y = Σ_m A_m k_mx sin(θ_m)
```

The sine is shared by both components; this is exactly divergence-free term-by-term. Choose wavevectors log-spaced in |k| with random direction, `A_m ∝ |k_m|^{-4/3}` so velocity amplitude `|k|A ∝ |k|^{-1/3}` and shell energy follows a Kolmogorov-like `k^{-5/3}` when modes are log-spaced [derived]. Set `ω_m = ±c |k_m|^{2/3}` (faster small eddies; eddy turnover ∝ 1/(k U_k), U_k∝k^{-1/3}) or `ω_m = U_mean k_mx` for frozen Taylor advection [derived; consistent with the temporal spread in S8]. With 6–12 modes this is visually rich and **never repeats exactly** if |k| and phases are incommensurate. But per-flake evaluation needs 6–12 `sin` calls (tens of ns) and is slower than noise on CPU; evaluate on the coarse grid instead (M×576 or M×2304 sin calls per update, cheap) or use a GPU. A pure sum of a few sines with integer k and equal spacing *does* repeat; avoid that.

**Recommendation:** keep direct analytic ψ→curl per flake at 150 flakes for simplicity; if implementing windows/wakes/grid fluid, move to a 64×36 streamfunction grid updated 4–8 Hz. For dense modes (6000 flakes), grid is clearly cheaper. Use 2 scrolling texture layers only if you want zero per-frame generation cost and accept repetition/tuning.

---

### 4. Wakes from a dragged pointer or moving window: **Lamb–Oseen vortex pairs + a moving capsule motor + rigid-motion potential**

**What:** Three complementary kernels, all cheap and divergence-free or local:
- **Bridson rigid-motion streamfunction** for the instantaneous near field of a moving body (pointer disk or window rectangle), so air within a boundary layer around it moves with it.
- **God of War's "moving motor" capsule** for a finite-difference velocity grid: it injects velocity in a cone along the swept segment from previous to current position. Exact shader code is available under MIT [S17]; the 2019 GDC talk describes the motor type and the 3×16×32 dynamic wind volume [S16].
- **Shed Lamb–Oseen vortex pairs** for memory in the wake: two opposite-sign vortices left behind, advected/diffused/faded, produce swirl behind a moving pointer or dragged window for ~0.5–2 s.

**Lamb–Oseen kernel [S23]:** for a vortex at c with circulation Γ and core radius r_c (`r_c^2=4νt` in viscous flow; in graphics keep r_c growing with age):
```
dx=x-cx, dy=y-cy, r2=dx^2+dy^2
f = Γ/(2π r2) * (1 - exp(-r2/r_c^2))
u += (-f*dy, f*dx)
```
Peak speed occurs at `r=1.121 r_c` and equals `0.638 Γ/(2π r_c) = 0.1015 Γ/r_c`; so `Γ ≈ 9.85 r_c U_peak` [derived]. Let `r_c(t)=sqrt(r_c0^2 + 4 ν_eff t)` (ν_eff tuned, e.g. so core doubles over wake life) and optionally decay Γ with `exp(-t/τ_Γ)` to make it vanish; physical circulation is conserved but core spreading reduces peak speed ~1/r_c. Cost: 1 sqrt + 1 exp + ~10 flops per vortex per affected flake. Two vortices per pointer/window pair is negligible at 150 flakes; cull by radius ~3–5 r_c.

**Vortex-pair wake signs:** for a stationary obstacle with relative wind left→right, use **top vortex clockwise (Γ<0), bottom counter-clockwise (Γ>0)**. At the midpoint between them both contribute leftward flow: the pair's recirculation opposes the free stream, matching a separated wake. For a moving body, compute relative wind `U_rel = U_ambient - v_body` and choose signs so the pair induces flow opposite to U_rel; this makes the wake trail behind the body and move with it. Spawn pair centres at `body_center - a·t_dir ± b·n_dir`, with `t_dir` along U_rel, `a` a fraction of body size (or just behind trailing edge), `b≈0.5–0.8×body_height/pointer diameter`, alternate/periodically. For a pointer, a single pair per 60–100 ms while speed > ~80 px/s works; let pair centres advect with local ambient wind and grow core. [Recipe derived from S23; no game-specific formula published.]

**Bridson rigid potential (2D analogue of eq. 6 in [S1]):** for a body with a reference point x0, linear velocity V, angular velocity ω (CCW positive):
```
ψ_rigid(x) = V_x(y-y0) - V_y(x-x0) - (ω/2)((x-x0)^2+(y-y0)^2)
```
Its curl is `v=(V_x - ω(y-y0), V_y + ω(x-x0))` — exact rigid motion. Multiply by a blend A(p) that is 1 at the body surface (and inside), smoothly falls to 0 at radius R+w (use the same ramp as above), and add to the ambient ψ: `ψ_total = ψ_ambient + A(p) ψ_rigid`. Curl of a sum/scalar multiple is still divergence-free; where A=1 and ∇A=0 the air moves exactly with the body, and there is no penetration. For a window, use its SDF or a rounded-box SDF for p; for a pointer use a disk. Cost: one SDF + one quadratic per moving body per nearby flake. This is the cleanest way to make a dragged window/pointer "drag air with it" without a grid; it has no memory, so add shed vortices for the swirl left behind.

**God of War moving motor (2D version of public MIT code [S17]):** parameters prev P0, current P1, radius R, force magnitude F. Let `L=|P1-P0|`, `d=(P1-P0)/L`. For sample x:
```
s = clamp(dot(x-P0,d), 0, L)
q = P0 + s*d
r = x - q
if |r| < R:
    blowDir = normalize(d + r/|r|)
    wind += F * blowDir
```
This is a capsule of air pushed along the segment, with a cone-like blow direction adding to radial. It is ideal for a fast pointer or a moving window edge on a velocity grid; the code also has directional (constant inside sphere), omni (`dir * F * min(1/|r|,5)`), and vortex (`F * cross(axis, r/|r|)`) motors [S17]. A 2D grid using these motors + diffusion/algebraic advection is (#6). If the pointer only moves slowly, the rigid potential is enough; if it sweeps fast, the capsule motor gives the right directional jet.

**Regularised Stokeslets / dipoles:** I would **not** use them here. A 2D Stokeslet (point force) has velocity
`u(x) = -f/(4πμ) ln r + (f·r) r/(4πμ r²)` [S30, eq. 8], which diverges logarithmically at infinity (2D Stokes paradox) and at the origin; regularisation smooths the core but not the far-field log growth. Net force must be zero, so only force dipoles/stresslets are local, and they are low-Reynolds viscous kernels, not a natural fit for inertial air/snow. Two Lamb–Oseen vortices or a fluid grid give better-looking wakes for less conceptual cost.

**Ghost of Tsushima "vorticles":** invisible wind particles with position, orientation, radius, and a local vector; their local axes (east/west/north/south/up/down) combine to produce circular vortices, linear gusts, and outward blasts. Emitters append to a small array, and regular particles brute-force sum all vorticles in range; the talk reports it works "even up to hundreds of vorticles" [S20]. This is a good model for pointer trails, candle/vent puffs, or closing windows: each emitter is a cheap analytic kernel summed per flake. Their exact kernel is not published, so implement the components as a normalized gust + Lamb–Oseen swirl + radial blast with smooth radius falloff; do not attribute the formula to the game. Cost: N_vorticles × ~20–40 flops per flake; 50 vorticles × 150 flakes = 7500 kernels/frame, trivial; at 6000 flakes × 50 = 300k kernels/frame, maybe ~1–3 ms, so bake vorticles into the velocity grid or cap active ones.

**Effort/risks:** Moving motor + Lamb–Oseen grid is medium; rigid potential is low. Risks: summing many non-zero-net-force kernels creates a background drift (Lamb–Oseen decays 1/r, so far-field sum can be large; bound sum radius); vortex pairs can spin too tightly if `r_c` is too small (cap tangential speed); fade old vortices to avoid a noisy accumulation.

---

### 5. The smallest gust model that feels alive without being periodic: **two Ornstein–Uhlenbeck processes + rare Mexican-hat gust events + height profile + occasional moving front**

**What:** Avoid a looping sine or repeating value-noise pattern in time. Use a zero-mean, unit-variance **Ornstein–Uhlenbeck** process (the continuous-time AR(1)), which has an exact discrete update and never repeats. Two processes at different correlation times give a slow swell plus fast chatter:
```
ρ_i = exp(-dt/τ_i)
a_i <- ρ_i a_i + sqrt(1-ρ_i^2) * N(0,1)        (N(0,1) from a fast PRNG)
m(t) = w_slow*a_slow + w_fast*a_fast
U(t) = U_mean(t) * max(0, 1 + I_turb * m(t)/sqrt(w_slow^2+w_fast^2))
```
With e.g. `τ_slow=4 s`, `τ_fast=0.5 s`, `w_slow=0.8, w_fast=0.6`, `I_turb≈0.2` (turbulence intensity 20 %), `U_mean` scaled to screen px/s [recipe derived from S25]. Cost: two multiply-adds + two RNG outputs per frame, O(1), no sin/cos, non-periodic. OU has a Lorentzian spectrum `S(f)∝1/(1+(2πfτ)^2)`; it rolls off as f^-2, shallower than Davenport/von Kármán at high frequency, but with two τ values it reads as living wind. If you want a closer spectrum, use the ready 4th-order Davenport IIR filter in [S27] (50 Hz coefficients) or sum 3–4 OU processes at τ={0.2,0.8,3,12} s.

**Add a sporadic "Mexican hat" gust event** (the IEC 61400-1 Extreme Operating Gust shape) rather than a continuous sine. From the Ashes documentation [S28]:
```
V(t) = V_hub (z/z_hub)^α
       - 0.37 V_gust sin(3πt/T) (1 - cos(2πt/T)),   0 ≤ t ≤ T
T = 10.5 s,  α = 0.2
V_gust = min(1.35(V_e1 - V_hub), 3.3 σ1 / (1 + 0.1 D/Λ1))
```
The profile is zero and flat at both ends; at t=T/2 it is a positive central gust +0.74 V_gust, and at t=T/6 and 5T/6 it has negative side lobes -0.185 V_gust — hence "Mexican hat". Start it every 15–40 s at a random phase; fade out if you interrupt it. For screen-scale decoration shorten `T` to 3–6 s and set the peak amplitude to ~20–50 % of base wind; do not chain events at a fixed period or it becomes periodic again. The event is deterministic, so combine with OU background.

**Height profile (wind grows with height):** neutral log profile from [S24]:
```
u(z) = (u*/κ) ln((z-d)/z0),  κ≈0.41
```
Typical z0: snow/ice 0.001–0.005 m, open grass 0.01–0.05 m, cropland 0.1–0.25 m, forest 0.5–1.0 m, suburban 0.1–0.5 m, urban 1–5 m [S24]. For a 2D screen without real height, map bottom→top to z and use either a log profile with small z0 or the IEC power law `U(y)=U_ref((y+ε)/(H+ε))^α` with α≈0.15–0.2 [S28]; keep the gradient gentle (e.g. 15–30 % speed increase bottom→top) so it reads as wind shear, not a sloping ramp. `ψ_mean(y)=∫U(y)dy`, so adding this to the streamfunction preserves divergence-free.

**Moving gust front across the screen (exactly divergence-free):**
```
ψ_front(x,y,t) = A * exp(-(x-x_f(t))^2/(2σ_x^2)) * sin(πy/H)
x_f(t) = v_front * t + x0   (wrap or restart off-screen)
v_x = ∂ψ/∂y = A (π/H) exp(...) cos(πy/H)
v_y = -∂ψ/∂x = A ((x-x_f)/σ_x^2) exp(...) sin(πy/H)
```
This is a localized roll/gust front: horizontal flow at top/bottom, vertical updraft/downdraft at mid-height, zero normal flow at screen top/bottom, and no net divergence. Let `σ_x≈0.15–0.3 W`, `v_front≈200–500 px/s`, amplitude a fraction of base wind. Run one front every ~8–20 s, not on a fixed loop, or modulate A by a slow OU variable. Cost: one exp + a few flops per flake if evaluated analytically, or bake into the coarse ψ grid at almost zero cost; at 150 flakes negligible.

**Other spectral references:** Davenport's PSD (from [S27]):
`Sv(ω) = 4800 v_m κ βω / (1+β²ω²)^(4/3)`, `β=600/(π v_m)`, `κ=1/[2.5 ln(z/z0)]²`; turbulence intensity `α=√(6κ)` (≈0.2 for their 17–35 m antenna; for open terrain ~0.15–0.25). von Kármán longitudinal PSD [S26]: `Φ_u(Ω) = σ_u² (2L_u/π) / (1+(1.339 L_u Ω)^2)^(5/6)`, with lateral/vertical forms of order `(1+(8/3)(2.678 LΩ)^2)/(1+(2.678 LΩ)^2)^(11/6)`. Both are spatial spectra; use `Ω=ω/V` for a fixed point. **Not needed for a screen decoration**, but good for choosing correlation times and amplitudes.

**Smallest model verdict:** for visual liveliness, two OU processes + height profile + a rare EOG pulse + a moving front is enough, has no period, and costs ~O(1) per frame. If you only do one thing: two OU processes + EOG pulses; add the moving front only if grass/snow must visibly sweep across the scene.

---

### 6. A 64×36 stable-fluids or lattice-Boltzmann solve gives real separation, but it is the wrong first tool for this overlay's CPU budget

**What you get:** A grid solver with window cells marked solid naturally produces stagnation, acceleration over the top/bottom corners, shear layers, a low-speed recirculation bubble in the lee, and (with enough resolution and little diffusion) unsteady eddies. Bridson's ramp alone does **not** produce a separated wake; a coarse fluid solve does. (God of War's dynamic wind is a 32×16×32 3D volume with 5 diffusion iterations, forward+reverse advection, and analytic motors, **no pressure projection**; they scrapped pressure and artists did not complain [S16]. That grid is not incompressible, but it leaves nice trailing wakes and is very cheap on GPU.)

**Stable fluids (Stam 1999; GDC 2003 code) on 64×36:** The GDC paper gives complete C code: semi-Lagrangian advection, Gauss–Seidel diffusion, Hodge projection with 20 Gauss–Seidel iterations, and internal boundaries via a boolean grid (objects at least 2 cells thick) [S14]. Cost analysis [S15]: per timestep, flops `(56+16I)N²`, bandwidth `(38+12I)N²` floats, with `I=20`; for 64×36 = 2304 cells that is **0.87 MFLOP and 2.56 MB per step** [derived]. At 60 fps that is only 52 MFLOP/s and 154 MB/s — theoretically trivial — but Stam's 2007-era open-source CPU implementation measured **74 Hz at 64²** on a 3 GHz Xeon 5100 (13.5 ms/step), because of memory latency/random advection and Gauss–Seidel passes [S15]. Scaling by cell count, 64×36 is ~7.6 ms/step in that unoptimized code; updating at 10 Hz costs ~1.3 ms/frame amortised, already exceeding today's whole 1.1 ms budget; at 20 Hz ~2.5 ms/frame. Modern optimized Rust with no density field, no/less diffusion and fewer iterations can be several times faster, and the theoretical bandwidth floor is ~0.26 ms/step at 10 GB/s, but treat "run 64×36 Stable Fluids every frame" as high risk. A 32×18 grid (576 cells) is ~4× cheaper but 60 px cells are too coarse for windows unless only the wake/large eddy is simulated; update at 5–15 Hz and interpolate ψ/velocity in time.

**Lattice Boltzmann (D2Q9) alternative:** 9 distributions per cell, BGK collision + streaming, bounce-back on solid cells, no global pressure solve. Standard D2Q9 weights are `ω0=4/9`, `ω1..4=1/9`, `ω5..8=1/36`; `f_i^eq = ω_i ρ [1 + 3 e_i·u + (9/2)(e_i·u)² - (3/2)u²]` in lattice units (`c=1`), collision `f_i* = f_i + (f_i^eq - f_i)/τ` [S21]. At 64×36 that is 20,736 f-updates/step (single buffer 83 KB, double 166 KB), roughly 0.5–1 MFLOPs/step if vectorized; no pressure iterations. It can be fast and handles arbitrary obstacles naturally, but: (a) weakly compressible lattice units need low Mach (`u_lattice≲0.1`), so for a wind of ~200 px/s and 30 px cells at 60 fps `u_lat≈0.11` and you need 2+ substeps; (b) moving walls with momentum exchange, inflow/outflow, and forces are more code than Stam's 100-line solver; (c) I found no CPU benchmark or Rust crate for this exact use, so the cost is **[estimate]** ~0.2–1 ms/frame at 64×36 with 1–2 substeps, code effort high. Not a first choice unless someone wants a dedicated real-time fluid toy.

**Panel methods:** source/doublet panels solve inviscid, irrotational, steady potential flow around a body; they are fast to factor once (64 panels is only ~O(10^5) ops), but by construction they cannot produce a separated recirculating wake unless you add free wake panels/vortices, and sharp rectangle corners produce singular velocities [S22]. For a rectangle in a screen view this is more math than a ramp + wake pair and gives less control. **Do not use.**

**Verdict:** For 150 flakes on a 1 ms budget, use analytic ramp + look-ahead lift + pair wake (findings 2/4). If you later want true wakes from the pointer and moving windows with evolving eddies, implement the small **no-pressure advected velocity grid** (next) rather than full Stable Fluids; only reach for a projected 32×18/64×36 solver if measured cost is acceptable and the visual difference is worth it.

---

### 7. If you do use a small grid for wakes, use the **God of War-style advected velocity grid** (diffusion + motors + forward/reverse advection), not a full fluid solve

**Recipe (2D, 64×36 or 48×27, f32):**
1. Base initialization: fill velocity from the coarse streamfunction grid or a scrolling texture; optionally add a few projection iterations only at initialization.
2. Each step (or 10–20 Hz):
   - **Motors**: add pointer/window moving-motor capsule, vortex, directional, omni kernels at nearby cells; optionally add base-wind forcing `α(u_base - u)` at cells away from wakes.
   - **Diffusion**: `u += D (avg4(u) - u)` for 1–3 passes. The public 3D port uses factor 0.00335, 3 passes, 6-neighbour diffusion, and reports no damping term; average wind speed fell 0.33→0.05 in 7 s and to ~0 in 17 s with no motors [S17][S18]. In 2D with 4 neighbours and 60 fps, choose D≈0.01–0.05 per pass and tune decay to 1–3 s for pointer wakes. Fixed-point quantization (1/4096) in the original port is not needed in CPU Rust; use f32.
   - **Advection**: forward scatter then reverse gather (or just one semi-Lagrangian gather) using bilinear weights; God of War uses both forward and reverse advection and found the combination important [S16][S17]. In 2D a gather is simpler and matches a scatter if motion per step < 1–2 cells; for 200 px/s pointer and 30 px cells at 60 Hz, motion is 0.11 cell/step, safe.
   - Optional: 3–5 Jacobi pressure iterations near motors only, or skip projection entirely like God of War. Skipping projection can create small convergence zones; if that is visible, project at 5 iterations on the whole 2304-cell grid (cheap relative to 20).
3. Sample bilinearly per flake; add high-frequency curl-noise detail faded out near solid windows/wakes.

**Cost:** 2304 cells × (motors + 3 diffusions + 2 advections) ~10–20k cell updates/frame; in Rust SoA/AoS scalar this is **[estimate]** ~0.02–0.15 ms/frame, far below a full Stable Fluids step, and it fits L1/L2 (u,v arrays ×2 = 36 KB for 64×36). Memory and arithmetic are trivial. It is not exactly incompressible; use it for **wake memory** and keep the large-scale/obstacle wind from a streamfunction ramp if you care about no-penetration.

**Effort/risks:** Medium (grid, advection, motor kernels). Risk: it can look blobby or leave permanent eddies if diffusion/damping is too low; cap velocity (`|u|≤u_max`), fade cells under threshold, clamp at screen edges or use outflow; moving window solid cells need re-rasterizing, but motors avoid a moving-mask pressure solve.

---

### 8. Settling / inertia: give flakes different response times by depth or size; the physics is already in the drag relaxation

**What the literature says:** Inertial particles in turbulence have Stokes number `St=τ_p/τ_η` (particle response time over Kolmogorov/eddy time). Near `St≈1` they cluster preferentially in strain regions and on the downward side of vortices ("preferential sweeping"), which enhances settling; snow field measurements [S29] found snow `τ_p≈1.7–20 ms`, `τ_η≈19.4 ms`, `St≈0.09–1.01`, particle clusters on the downward side of vortices, and mean settling ~7× the still-air terminal velocity (their previous study ~3×). Snow is not a passive tracer; its fall speed and inertia matter. Our current model already has a relaxation `v -> wind`; making `τ_p` (and gravity/terminal speed) vary per flake is the cheapest way to get different-depth responses and more natural trajectories.

**Exact update (no extra cost):** If `dv/dt = (u_eff - v)/τ_p + g`, then over dt with constant u:
```
e = exp(-dt/τ_p)
v_new = e*v_old + (1-e)*(u_eff + v_terminal)     (v_terminal = τ_p*g for Stokes drag)
```
The same formula works at variable dt, and `α=1-exp(-dt/τ_p)` is the relaxation factor. Today's flake already relaxes exponentially, so just vary `τ_p` per flake: `τ_p = τ_far + (τ_near-τ_far)*depth01`, e.g. 0.04 s (far/small, follows wind) to 0.25–0.35 s (near/large, lags and overshoots); tie `|v_terminal|` to `τ_p` or to visual size if you want consistency. Existing parallax/depth can be `depth01`; no new state. On-screen eddy times are ~0.5–2 s, so these τ values put near flakes at St~0.1–0.5 (where preferential effects are visible but not extreme) and far flakes at St~0.02–0.1 (tracer-like).

**First-order inertial drift (optional, one lookup):** The small-St expansion of the drag equation is
```
v ≈ u + τ_p g - τ_p (u·∇)u
```
The last term is the inertial drift: particles lag curved streamlines and are centrifuged out of vortices. Precompute `a=(u·∇)u` on the coarse grid (central differences; cheap) and add `-τ_p a` to the sampled wind for near/large flakes. In 2D, `(u·∇)u = ∇(|u|²/2) - u×ω`; the gradient term pushes particles toward lower-speed strain regions and the `u×ω` term sweeps them. This is physically motivated and gives depth-dependent clumping **without** making the underlying air field divergent. Keep `τ_p` modest and cap the drift; near-critical St can create strong clusters and 3–7× settling enhancement, which is probably too much for a calm desktop overlay. Cost: one extra vector lookup per flake (or compute from grid) ~few ns; negligible.

**Crossing trajectories:** A fast-falling particle crosses eddies in less time than their turnover, decorrelating the wind it sees and reducing its response to small eddies. In our simulation this happens naturally because the wind is evaluated at the moving flake position; the relaxation with large `τ_p` also low-pass filters fast eddies. Just ensure the coarse grid updates fast enough relative to fall time (4–8 Hz for 1–2 s eddies is fine) and do not sample a stale wind at the old position. No extra term is needed.

**Euler artifact warning:** Even with a perfectly divergence-free wind, explicit position update `x += v dt` is not area-preserving. For solid rotation with angular speed ω, one Euler step multiplies area by `1+(ωdt)²`; the article [S13] gives a worked example: ω=2 s^-1, dt=0.1 s → radius grows 1.000→1.0198 after one step and 1→1.2167 after 1 s (10 steps), while the exact flow keeps radius 1. At 60 fps and ω~2 rad/s, `(ωdt)²≈0.0011` per step, ~7 % area growth over 1 s if uncorrected — this can look like clumping/voids in vortices. Use a midpoint/trapezoid position update (`x += 0.5*(v_old+v_new)dt`, or evaluate wind at predicted midpoint) for the advected part if you see density artifacts. Inertia/preferential concentration is separate; do not "fix" it with divergence.

---

### 9. Rust speed: the wind field is not the bottleneck, but SoA + static hash + grid batching is easy and future-proof

**Published numbers (real benchmarks, not guesses):**
- FastNoise Lite C++ (scalar, clang-cl 10, Intel 7820X @4.9 GHz), million points/s [S31]: 3D Value 64.13, 3D Perlin 47.93, 3D OpenSimplex 36.83, Cellular 12.49; 2D Value 114.01, 2D Perlin 92.83, OpenSimplex 71.30, Cellular 39.15. FastNoise2 AVX2 [S32]: 3D Value 494.49, Perlin 261.10, OpenSimplex 268.44, Cellular 52.43; 2D Value 776.33, Perlin 624.27, OpenSimplex 466.03, Cellular 194.30.
- `simdnoise` Rust crate Criterion benchmark, single-threaded, i7-6700 @3.4 GHz [S33]: 2D 4K (3840×2160) FBM, 3 octaves: scalar 888 ms, SSE2 225 ms, SSE4.1 186 ms, AVX2 108 ms. 3D 128³ Cellular: scalar 1400 ms, SSE2 128 ms, SSE4.1 94 ms, AVX2 47 ms. It provides SSE2/SSE4.1/AVX2/AVX-512/NEON with runtime feature detection and f32/f64 output.
- `noise` crate issue #180 has a real microbenchmark comment (hardware unspecified): 2D Perlin **13 ns** with a permutation-table hash vs **23–28 ns** after replacing it with a TEA hash; the maintainers kept the permutation table [S37]. Treat those as anecdotal but useful relative numbers.
- Wavelet noise for comparison: 0.81 µs/evaluation on a 1.4 GHz G4 vs 1.06 µs for highly optimized RenderMan Perlin (2005), with a 128³ coefficient tile using 8 MB [S7]. It is band-limited and nice for textures, but far slower than modern lattice hash noise and has no built-in analytic time dimension.

**What to do in this codebase [recommendations, backed by the above]:**
1. **Do not spend days chasing wind CPU time at 150 flakes.** Two 3D value evaluations at 15.6 ns (scalar proxy) = 4.7 µs/frame, 0.03 % of a 60 fps frame. At the 6000 cap it reaches 187 µs/frame (~1.1 % of frame time), still less than the canvas redraw. Focus wind work on the curl/obstacle/wake model; use a coarse grid if you go to dense modes.
2. **Structure-of-arrays (SoA)** for the per-flake wind loop: `xs: Vec<f32>`, `ys: Vec<f32>`, `taus: Vec<f32>`; compute `wx`, `wy` into separate arrays, then update `vx`, `vy` in a second branchless loop. AoS `Vec<Flake>` with per-flake branches and gathers makes auto-vectorization much harder.
3. **Auto-vectorizable noise / explicit f32x8:** On stable Rust, `std::simd::f32x8` is still a nightly-only feature [S41]. Use `wide::f32x8` (stable, portable, Zlib/Apache/MIT) or `simdnoise` for bulk grid generation. `wide` uses compile-time CPU features: on x86 you must build with `RUSTFLAGS="-C target-cpu=native"` (or target-feature=+avx2,+fma) to get AVX2/FMA; it has no runtime feature detection, and shipping a `target-cpu=native` binary can crash on older CPUs [S38]. For a portable overlay either accept SSE2/4-wide, use runtime dispatch (`is_x86_feature_detected!` + `#[target_feature]`) in your own kernels, or use `simdnoise`'s runtime-detected engines for grid fills. If you use `wide::f32x8` with AVX2, write the value/Perlin noise arithmetic branchlessly (floor via `floor()`, integer hashes in vector lanes) so one vector loop computes 8 flakes' potentials and derivatives.
4. **Hash choice:** For scalar per-flake noise, a permutation/gradient table (e.g. `noise` crate) is fastest (13 ns vs 23–28 ns for TEA), but table gathers do not vectorize and can cause directional artifacts unless the gradient table is well balanced. For SIMD/grid noise, arithmetic hashing wins. A good cheap integer hash from FastNoiseLite's Rust port [S35]:
```
h = seed ^ (x*501125321) ^ (y*1136930381)      // 3D adds z*1720413743
h = h.wrapping_mul(0x27d4eb2d)
h = h.wrapping_mul(h); h ^= h << 19
return h as f32 * (1.0/2147483648.0)           // [-1,1)
```
It uses 4 corner hashes per 2D cell, 8 per 3D cell, and needs no LUT; vectorizes well. Avoid `sin(dot(...))*43758.5453` hashes (slow and precision-dependent). Use a static 16–64-entry gradient LUT if doing gradient noise; keep it in L1; avoid 256+ entry permutation gathers in inner SIMD loops.
5. **Crate fit:** `noise` (Apache-2.0/MIT, f64, flexible, permutation tables, no explicit SIMD) is fine for a handful of calls; `noise-functions` (MIT/Apache, f32, static hashes, tiny, optional nightly `nightly-simd` fast paths) is a good lightweight fit for per-flake scalar noise [S34]; `simdnoise` (Apache/MIT, runtime SIMD, f32/f64) is best for filling the coarse ψ grid (call its bulk/grid API, not per-point) [S33]; `fastnoise-lite` (MIT) is a portable full-featured option [S31]; `fastnoise2` Rust wrapper (MIT) brings a C++/CMake dependency and is only worth it if you generate noise in batches/blocks with AVX2/AVX-512, not for 150 scalar point queries [S39][S32]. `wide` is the straightforward stable f32x8 vector type [S38].
6. **LUTs:** Smoothstep/derivative polynomials are cheap; a 256-entry fade LUT costs a cache access per lane and is usually slower than the polynomial in SIMD, and random LUT gathers hurt auto-vectorization. A small gradient table (16–64 vectors) is the only LUT worth keeping. Use `f32` throughout; `f64` doubles memory/bandwidth and `noise`'s generic API can constrain inlining.

---

## 2. Details, grouped by theme

### 2.1 Divergence-free procedural turbulence: exact formulas and what each costs

**2D curl noise / streamfunction.** Full details in Top Finding 1. Key facts from Bridson et al. [S1]: in 2D the potential is scalar, `v=(ψ_y,-ψ_x)`; their examples use Perlin noise for ψ; in 3D they use three Perlin noises as a vector potential; they evaluate derivatives by finite differences with `10^-4` of domain, which works in single precision, but analytic derivatives are cheaper and cleaner. Their paper explicitly recommends multiplying the *potential* by any spatial amplitude modulation (`v=curl(Aψ)`) because multiplying the velocity by A breaks incompressibility. That is useful for fading turbulence near windows/pointer/wakes.

**3D curl / DeWolf / bitangent.** In 3D, `v=∇×ψ` for vector ψ=(ψ1,ψ2,ψ3); DeWolf's 2005 construction `v=∇f×∇g` using two scalar noises is divergence-free because cross products of gradients are perpendicular to both gradient fields and mixed partials cancel [S2][S3]. Bitangent noise computes both gradients in one simplex lookup with two PCG-derived corner gradients; on a GTX 1060 at 1280×720×10 evaluations, 3D simplex noise 1153 µs and optimized bitangent 3D 1534 µs (~33 % more), 4D simplex 1798 µs vs bitangent 4D 2413 µs (~34 % more); the reference two-call version is 2991 µs (3D) / 4365 µs (4D) [S3][S4]. **In 2D this is not applicable**: only one scalar gradient is needed; there is no second gradient to cross. If someone suggests bitangent for our 2D side view, the correct answer is "2D curl noise is already the one-gradient special case."

**Perlin & Neyret flow noise.** They rotate each Perlin lattice gradient vector over time (all gradients rotate coherently, rotation rate proportional to spatial frequency) to get swirling without changing the instantaneous noise statistics; then they add pseudo-advection by displacing finer octaves by a coarse turbulence field, with structure memory M [S5][S6]. It is designed for **textures**, not point-advected particles; Bridson says it cannot directly drive moving particles or solids [S1]. Adaptation for us: use a rotating-gradient Perlin field as the streamfunction ψ, so curl gives a time-evolving divergence-free velocity; rotation gives cheap "boiling/swirling" without a 3D time coordinate. No analytic derivative is provided by flow-noise itself, so you would need the Perlin analytic gradient; the rotation rotates both ψ and its gradient. As a texture/background layer it is cheap; as a per-flake 3D vector field it is not the right tool.

**Wavelet noise (Cook & DeRose 2005).** Band-limited, nearly alias-free, differentiable noise; evaluation uses a quadratic B-spline over 3 coefficients per axis (27 coefficients in 3D, 9 in 2D) from a precomputed tile; 128³ tile = 8 MB; 0.81 µs/eval vs 1.06 µs Perlin on a 2005 G4 [S7]. Good if you need band-limited textures or low-aliasing displacement; not worthwhile for per-flake wind (memory, no built-in time, no divergence-free; would need curl of finite differences).

**Fourier / spectral synthesis (Shinya & Fournier 1992; Stam & Fiume 1993; Fung et al. 1992; Rosales & Meneveau 2006).**
- Shinya & Fournier model wind as a spatio-temporal stochastic field derived from power spectrum/autocorrelation and inverse FFT; they use Taylor's frozen-field hypothesis for time evolution [S9].
- Stam & Fiume separate large-scale primitives from small-scale homogeneous turbulence; for the small scale they generate a **4D (3 space + time) periodic velocity lattice** via inverse FFT, with incompressible isotropic cross-spectrum `Φ_ij(k,ω)=E(k,ω)/(4πk^4)(k²δ_ij-k_i k_j)`, Kolmogorov spatial spectrum `E_K(k)∝k^{-5/3}` above an inertial wavenumber, and temporal spread `G_k(ω)=1/(√(2π)kσ) exp(-ω²/(2k²σ²))` so small eddies evolve faster [S8]. The 4D grid is periodic and sampled with 4-linear interpolation; memory/compute is O(N^4), and it cannot handle arbitrary solids or spatially varying amplitude [S1][S8]. Great for offline/periodic precomputation, too heavy for point queries on CPU in our overlay; a 2D/3D **tile** generated this way and scrolled is a fine offline option.
- Fung et al. kinematic simulation uses 38–1200 random Fourier modes satisfying continuity, with Kolmogorov spatial spectra; large eddies advect small eddies, and small eddies decorrelate as they are advected [S10]. This is the classic "sum of moving Fourier modes" alternative to FFT: evaluate `u(x,t)=Σ_n [A_n cos(k_n·x+ω_n t)+B_n sin(...)]` with `k_n·A_n=k_n·B_n=0`. In 2D this reduces to the streamfunction sum in Top Finding 3; no grid, non-periodic if k/ω are arbitrary, but per-point evaluation scales as O(M).
- Rosales & Meneveau synthesize non-Gaussian turbulence by starting from Gaussian random-phase Fourier modes and deforming via a minimal Lagrangian map, then imposing divergence-free [S11]. It is a research/offline method; not a cheap per-flake field.
- **Moving vortices** (kinematic simulation variant): instead of Fourier modes, sum N_v Lamb–Oseen vortices with random circulations ±Γ_n, core radii r_cn, and positions advected by the large-scale flow. It is divergence-free, localized, and has natural vortices/strain; cost per point is O(N_v) sqrt/exp, so evaluate on a coarse grid or keep N_v≈8–16. It can reproduce a Kolmogorov-like range if r_c and Γ are power-law distributed, but I found no ready formula for exact spectrum; use Fourier modes if you need a controlled spectrum [own assessment].

**Verification test:** sample `div = (vx(x+ε)-vx(x-ε)+vy(y+ε)-vy(y-ε))/(2ε)` on a dense grid; analytic curl should be at float noise (~1e-5 of |v|/L for ε≈0.01L). Also check the density of 10k tracers after 5 s with no inertia: uniform density should remain uniform if integration is midpoint/RK2; Euler will show O(dt²) drift.

---

### 2.2 Coarse-grid and texture details: resolution, cost, and error

**Streamfunction grid update code sketch:**
```
// Two time slices psi0, psi1 on (GX+1) x (GY+1) nodes; grid clock dt_grid=0.125..0.25 s
// At tick: psi0 = psi1; psi1 = generate_psi(time+dt_grid)  (with obstacle ramp already applied)
// Each frame: alpha = (t - t0)/dt_grid
// For sample (x,y): find cell; fetch 4 corners from psi0 and psi1, lerp time first:
//   p00 = mix(p00_0,p00_1,alpha), etc.
// Then use bilinear-curl formula in Top Finding 3.
```
If `psi` is generated from a 3D noise field, time interpolation is redundant with the 3D noise's z coordinate; choose one (grid time interpolation lets you generate at 4 Hz; 3D noise per flake evolves continuously). Grid time interpolation is what lets the 4 Hz cost win.

**Resolution table (my estimates):**
| Grid | Cell at 1920×1080 | Update | Nodes | Grid gen at 4 Hz (one 20.9 ns eval) | Visual |
|---|---|---|---|---|---|
| 128×72 | 15 px | 4 Hz | 9216 | ~12.8 µs/frame amortised | very smooth, memory 72 KB/slice |
| 64×36 | 30 px | 4–8 Hz | 2304 | ~3.2 µs/frame at 4 Hz | safe for dense fields; mild tangential jumps |
| 32×18 | 60 px | 4 Hz | 576 | ~0.8 µs/frame | fine at 150 sparse flakes; grid bands visible dense unless bicubic |
| 16×9 | 120 px | 2 Hz | 144 | ~0.1 µs/frame | visibly blocky; only for broad gusts |

**Tiling textures:** sample `u = TexA((x - vx1*t)/L1, (y - vy1*t)/L1) + TexB((x - vx2*t)/L2, y/L2)` with TexA/B generated from periodic curl noise or a periodic Fourier ψ. If both layers are pure translations of divergence-free fields, the sum is divergence-free before filtering. Repeat period = L. At 1920 px wide, L=512 repeats ~3.8×; add a slow amplitude modulation and a third rotated layer if visible. CPU cache: 256² RG32F = 512 KB, 512²=2 MB, 1024²=8 MB. If you store ψ in one channel and compute a finite-difference gradient, you need 3 taps or analytic bilinear derivative from a 2×2 block of ψ texels (4 loads, gives exact piecewise-bilinear curl, but notes the zero-lattice issue if the tile came from value noise).

**Sum of sines cost:** 8 modes, 2D grid 64×36 update at 4 Hz = 2304×8 = 18k sin calls per update, 73k/s = trivial (~0.05 ms/s? Actually sin ~10 ns → 0.73 ms/s = 0.012 ms/frame); per-flake direct 8 sin × 150 ×60 = 72k sin/s (~0.7 ms/s, ~0.012 ms/frame) also fine! Wait: 8 modes ×150 flakes×60=72,000 sin/s; libm sin ~10–20 ns → 0.7–1.4 ms/s, i.e. ~0.02 ms/frame. That's not slower than noise per frame after all; but each flake has 8 sin instead of 1 noise; per flake 8 sin ~80–160 ns vs 31 ns for two values, ~3–5× more flake cost, still only ~0.02 ms/frame at 150. At 6000 flakes 8 modes = 2.88M sin/s ~0.03–0.06 s/s = 0.5–1 ms/frame, so grid it. Good to include numbers.

**Error intuition:** For a sine mode with wavenumber k, piecewise-linear interpolation of ψ has derivative amplitude `sinc(kh/2)` and phase shift; velocity error near cell edges is O((kh)²) relative for a pure sinusoid, while for general smooth fields the tangential derivative can jump by O(h ψ''). 64×36 at 30 px with dominant wavelength 200–300 px gives kh≈0.6–0.9, bilinear amplitude error ~5–10 %; 32×18 gives kh≈1.2–1.8, ~20–35 % and visible cell shear. Bicubic cuts error to O((kh)^4) with C1 velocity. [own estimate]

---

### 2.3 Clumping: evidence and how bad independent value noises are

- **Primary evidence:** Bridson et al. Introduction: "Perlin's eponymous noise function is frequently used in practice to generate random velocity fields; however, these fields generally contain many sinks ('gutters' where particles accumulate) since they are not divergence-free. The divergence-free condition ... is one extremely important visual characteristic of everyday fluids" [S1]. They show incompressible 2D noise with solid boundaries in Fig. 1 and swirling particles in later figures.
- **Secondary evidence/pictures:** The bitangent-noise post/README shows a particle system updated with divergence-free noise and a smoke-ball shadertoy [S3][S4]. `Improving Curl Noise` intro states divergence-free fields "contain neither sinks nor sources", particles "never get stuck or be repelled from specific regions", and shows stream curves in Fig. 1 [S2]. Smash's demoscene particle system found a grid solver too limited/slow and switched to layered curl noise [S12]. The curl-noise article has animated vectors and the explicit Euler density-error example [S13].
- **How bad is our two-component value noise?** For independent, statistically identical component noises `u=N1`, `v=N2`, `div = ∂xN1 + ∂yN2`; the two derivatives are independent with equal variance σ², so `Var(div)=2σ²`. The curl `∂xN2 - ∂yN1` has the same variance. So on average **convergence/divergence is as strong as vorticity**: half the field is locally converging, and a spatially varying wind spends long enough in one sink to gather flakes. With 150 flakes, this shows as uneven strings and gaps rather than a uniform snow curtain, especially in low-wind scenes; at 6000 flakes it becomes obvious dense knots and empty lanes aligned with the noise lattice. The exact pattern depends on noise offsets/time, but value-noise cells are axis-aligned, so streaks tend to be grid-aligned. Switching to one streamfunction makes the instantaneous air field divergence-free; remaining nonuniformity is from inertia (real), the Euler position update (numerical), and finite sample count.
- **Pictures to show a reviewer:** Bridson Fig. 1 (2D incompressible flow around boundary) [S1]; bitangent README particle image [S3]; `Improving Curl Noise` Fig. 1 stream curves (Euler vs reprojected/RK4) [S2]. The last also demonstrates a numerical issue: even with exact divergence-free DFVN, plain Euler trajectory integration drifts off the streamlines; their reprojection method fixes it for stream-curve visualization, but for particle motion the practical fix is smaller dt / RK2, not reprojection.

---

### 2.4 Window obstacle details and alternatives comparison

**Signed distance to an axis-aligned rectangle** `[x0,x1]×[y0,y1]`:
```
qx = clamp(x, x0, x1); qy = clamp(y, y0, y1)
dx = x - qx; dy = y - qy
outside d = sqrt(dx*dx + dy*dy) (if dx or dy nonzero)
inside  d = -min(x-x0, x1-x, y-y0, y1-y)
normal outside: n = (dx,dy)/d  (pointing from rectangle to sample)
```
Union of windows: `d = min_k d_k` (inside if any d_k≤0). For a flake, only windows with bounding boxes expanded by d0 need testing; keep an active-window list.

**Window flow presets (usable directly):**
- Wind usually left→right. Relative wind `U_rel` can change sign if pointer/window motion dominates; wake pair should flip/rotate with `U_rel`.
- Ramp d0: 40–100 px depending on window height; or `d0=min(0.6*window_height, L)`. Too large and windows choke gaps; too small and flow makes a sharp kink.
- Look-ahead lift: sample SDF at `p`, `p + 0.25R vhat`, `p + 0.5R vhat`; if ahead is blocked and the top edge is above/close, add upward velocity ~`k*U` (k≈0.3–0.8) scaled by proximity, only when `vy` is not already upward. Ghost used several samples ahead and "upwards velocity in advance" [S20]. Blend out after clearing the top edge to avoid flakes levitating forever.
- Wake pair: if wind left→right, right side of window is lee. Place pair at `x = x1 + 0.35*b`, `y = y_top - 0.25*b` and `y = y_bottom + 0.25*b` where `b≈0.5–0.8*(y1-y0)`, core radius `r_c≈0.25*b`, Γ≈0.5 U b, top negative/bottom positive. If wind reverses, mirror x and flip signs (or rotate positions around window). Scale by `wake_strength = clamp(|U_rel|/U_ref,0,1.5)`. Modulate Γ by slow noise to avoid a frozen look.

**Comparison table:**
| Option | Top-edge streaming | Sheltered lee | Lee eddies | Per-frame cost (150 flakes; 6000) | Effort | Verdict |
|---|---|---|---|---|---|---|
| Bridson ramp only | yes (no penetration, slip) | no | no | ~1–3 µs; ~40–120 µs [est] | low | base layer |
| + Ghost look-ahead lift | yes, strong | partial | no | +0.5–2 µs; +20–80 µs | low | recommended |
| + Lamb–Oseen wake pair | yes | yes | yes (steady pair) | ~1–2 µs; tens µs | low–med | recommended |
| Panel method | yes (potential) | no (attached) | no unless wake panels | precompute; O(N) lookup | med–high | dead end |
| 2D stable fluids 64×36 | yes | yes | yes, unsteady | 1.3–2.5 ms/frame amortised at 10–20 Hz in 2007-style code [S15]; optimized less | high | only if dedicated |
| 2D LBM D2Q9 64×36 | yes | yes | yes | ~0.2–1 ms/frame at 1–2 substeps [est] | high | not first choice |
| Advected velocity grid (no pressure) 64×36 | via ramp separate | yes | yes, trail memory | ~0.02–0.15 ms/frame [est] | medium | best for pointer/moving wakes |

**Moving solid windows in a fluid grid:** if you do build a solver, re-rasterize the rectangle mask each time geometry changes; cells inside are solid (set velocity 0 or rigid velocity), pressure Neumann; for transient motion, set solid-cell velocity to window velocity or inject a moving motor at leading edges. Small windows thinner than 2 cells vanish/leak [S14]; at 64×36 a 30 px window is one cell, so use 96×54 if real windows are thin, or avoid grid solver and use ramp + analytic wake.

---

### 2.5 Wakes & moving bodies: additional formulas and tuning

**Lamb–Oseen as a streamfunction?** Velocity kernel diverges 1/r far from the core (circulation), so sum of pairs cancels far field if opposite signs. For a pair separated b, far field is a dipole decaying ~1/r²; good. If you need to add vortices into a ψ grid, a smooth vortex streamfunction is `ψ_v = -(Γ/(4π)) [ln(r²+r_c²)]` whose curl gives a regularized vortex `v_θ = Γ/(2π) r/(r²+r_c²)` (not exactly Lamb–Oseen but smooth and no exp); peak at r=r_c, value Γ/(4π r_c). Lamb–Oseen is better physically; the log form is cheaper (one log or even rational) and integrates into ψ directly.

**Vortex pair shear:** for a counter-rotating pair with separation b and core r_c, use `Γ` around `0.4–0.8 U b` as above; stronger creates a jet/reverse-flow that may exceed local wind and push flakes backward upwind of the wake box; cap pair influence with a smooth envelope in space (`exp(-r²/(3b)²)`) so no cutoff discontinuity.

**Regularized Stokeslet formulas (for completeness, not recommended):** 2D free-space Stokeslet from [S30]:
```
u(x) = -f/(4πμ) ln r + (f·r) r/(4πμ r²)
```
The regularized blob version replaces `ln r` and `1/r²` with blob-smoothed terms (eq. 6 of [S30]); it removes the origin singularity but still grows logarithmically at infinity. A pair of opposite forces cancels the log; a stresslet decays faster. At our Reynolds number (user waving pointer in air), viscous Stokes flow is not the right physical regime; vortex dipoles/motors are both cheaper and look better. If you must use a Stokeslet-like drag, subtract the mean flow over the screen (forces sum to zero) to avoid a global drift.

**Moving-window rigid potential:** For a window translating with V (no rotation), `A(p)` can be based on the rectangle SDF: `A=1` for d≤0 (inside) and smoothly to 0 at d=w outside. Then `ψ_total=ψ_ambient+A(p)ψ_rigid` is divergence-free and matches the window's translation at its surface. The near field is a dipole-like potential flow around the body plus uniform interior motion; it pushes air ahead and pulls it behind in a reversible way, not a wake; combine with wake pair or grid for memory. Cost: one SDF plus ~15 flops per flake near window. If windows are mostly static, only activate for moving/closing windows.

**Pointer as vorticle emitter (Ghost-style):** each pointer sample adds a vorticle with position, radius (~20–40 px), local vector `v_pointer`. Evaluate contributions:
- gust component: `u += v_hat * G * smoothstep(1 - r/R)` (inside radius)
- swirl component: `u += tangent(r_hat) * Γ/(2πr)(1-exp(-r²/r_c²))` (use R≈3r_c)
- blast component: `u += r_hat * B * (1-r/R)^2`
Then total per flake is sum over active vorticles. Ghost's exact combination is not published; this is a parametric family that covers their three modes. For pointer drag, set G∝pointer speed and Γ∝speed×R; for click, one outward blast; for window close, a line of vorticles along the closing edge. Cap active vorticles to 32–64; fade lifetime ~0.5–1.5 s.

**Advected impulse grid vs vorticle list:** vorticle list has no memory of advection (unless you move emitters with wind) and cost O(N_v×N_flakes); a 64×36 grid has memory and cost O(cells + N_flakes), and can share base wind/obstacles. For 150 flakes and a handful of pointer vortices, list is simpler. For a dragged large window or many emitters, grid wins. Both are far cheaper than full NS.

*Search limitation:* I did not obtain a primary technical write-up for Horizon or Unreal Engine wind internals from the sources reachable here, so I make no claims about their implementations. The concrete game-engine evidence in this report is God of War [S16][S17][S18] and Ghost of Tsushima [S19][S20].

---

### 2.6 Gust / atmospheric details

**Davenport (from [S27]):**
`Sv(ω)=4800 v_m κ βω/(1+β²ω²)^(4/3)`, `β=600/(π v_m)`, `κ=1/[2.5 ln(z/z0)]²`, turbulence intensity `α=√(6κ)`. For z=17 m, z0=0.1–0.3 m, κ=0.006–0.010, α≈0.19–0.24. Their 4th-order filter:
`H(s) = (3.9021 s³ + 230.1426 s² - 686.3151 s + 3.4197)/(0.331 s⁴ + 38.2997 s³ + 224.7118 s² + 22.7788 s + 0.3538)`
and at 50 Hz:
`Hd(z) = (0.1584 z³ - 0.3765 z² + 0.2716 z - 0.0534)/(z⁴ - 2.9951 z³ + 3.0893 z² - 1.1930 z + 0.0988)`; white noise of unit std in → gust velocity of unit std out [S27]. This is overkill if OU is enough, but it is a ready one-line IIR if you want a true Davenport gust spectrum.

**von Kármán [S26]:** longitudinal PSD `Φ_u(Ω)=σ_u² (2L_u/π)/(1+(1.339L_uΩ)^2)^(5/6)`, lateral/vertical `Φ_v(Ω)=σ_v² (2L_v/π)[1+(8/3)(2.678L_vΩ)^2]/[1+(2.678L_vΩ)^2]^(11/6)`, with `Ω` spatial frequency (rad/m), `σ` std, `L` integral scale; temporal conversion `Ω=ω/V`. Use for choosing `τ`/amplitude, not for per-frame simulation.

**Ornstein–Uhlenbeck exact update:** see Top Finding 5. `τ` is correlation time; a single OU is stationary Gaussian with std Σ (set by `σ` in the SDE or by initial scale), not bounded; if wind must not reverse, use `U=U0*exp(I*m)` or clamp. For flicker-free gusts, update at frame dt using exact `exp(-dt/τ)` rather than Euler, so variable frame time is stable.

**IEC EOG / Mexican hat:** exact formula in Top Finding 5. Note `V_gust` can be interpreted directly for decoration: `V_gust=0.3*U_mean` gives peak +0.222U and side lobes -0.055U; a stronger event `V_gust=0.8U` gives +0.59U peak, very visible. Duration 10.5 s is long for a desktop; scale time by 0.3–0.6 (3–6 s). Do not use EOG as continuous turbulence; it is a single deterministic transient, and repeating it on a timer looks periodic.

**Log profile and roughness [S24]:** `u(z)=u*/κ ln((z-d)/z0)` neutral; `κ≈0.41`; displacement d≈2/3–3/4 obstacle height for canopies; z0 ranges as in Top Finding 5. For a screen-space side view, either use `(y/H)^α` power law with α≈0.15–0.2 [S28] or map screen y to a small height range with z0≈1–5 % of H; keep the effect subtle. Wind at the very bottom (ground) should not be zero if ground is km below; adapt to ground line.

**Gust front:** formula in Top Finding 5. This is a compact streamfunction bump moving horizontally; it creates a pair of counter-rotating rolls at the front, giving visible swirling/gust sweep without a periodic sine. Combine with `U(t)` base; if amplitude A is modulated by a slow OU variable and front intervals are randomized, it reads as irregular weather. Cost on a 64×36 grid at 4 Hz: one exp per node ~2304 exp per update, trivial; per flake analytic one exp; negligible.

---

### 2.7 CPU / Rust implementation details and benchmark reading

**Break down where time goes:**
- 150 flakes, two 3D value noises (~31 ns) = 4.7 µs/frame; even at 6000 flakes, 187 µs/frame. The current 6–7 % of a core at 60 fps = 1.0–1.17 ms/frame, so wind noise is ~0.4 % of the current total at 150 flakes and ~15 % at the 6000 cap (if using scalar FastNoiseLite-like code). A 64×36 ψ grid at 4 Hz is 3–6 µs/frame; it saves ~0.16 ms/frame at the cap. So **wind-field CPU optimization is secondary to rendering** except at the cap; choose the model for look/obstacles first.
- If adding obstacles/wakes: analytic SDF/ramp/pair is ~5–100 µs/frame depending on count, still under 10 % of the current budget at 150 flakes. A full Stable Fluids grid can be 1–2.5 ms/frame (unoptimized 2007 code), so it is the only wind choice that threatens the budget.

**SoA + f32x8 sketch:**
```
// batch 8 flakes at a time
let x = f32x8::from_slice(&xs[i..i+8]);
let y = f32x8::from_slice(&ys[i..i+8]);
// compute ψ_x, ψ_y branchlessly in f32x8
// (floor, integer hash, fade, derivative) — no per-lane branches
let (vx, vy) = (dy_psi, -dx_psi);
vx.to_array().copy_from_slice(&wx[i..i+8]); ...
// separate scalar/vector loop for velocity relaxation and position
```
`wide::f32x8` is stable; to get AVX2/FMA compile with `-C target-cpu=native` or `-C target-feature=+avx2,+fma`. `std::simd` is nightly-only [S41]. For portable binaries, use runtime `is_x86_feature_detected!` and dispatch to AVX2/SSE2 kernels, or let `simdnoise` dispatch for grid generation. `simdnoise` also supports f64, but f32 is enough for snow.

**Hash/LUT summary:**
- Integer cell coordinates can be hashed with one multiply/xor per corner; compute `x0 = i*PRIME_X`, `x1=x0+PRIME_X`, same y, then hash each corner; this avoids 4 separate multiplications (FastNoiseLite pattern [S35]).
- Hash quality matters: sequential integer coordinates with weak xors (`i ^ (j<<1)`) create visible diagonal/axis-aligned artifacts; use primes/mixes. The FastNoiseLite mix above is cheap and decent; PCG/xxHash-style finalizers are more expensive and not needed for 2–4 corner noise.
- Table lookup (permutation + gradient table) is faster scalar (13 vs 28 ns in noise-rs issue [S37]) but not vectorizable with cheap gathers; static small gradient table may be okay in scalar. Avoid 256-entry permutation gathers in f32x8 loops; compute hashes arithmetically.
- `noise` crate uses f64 and per-instance permutation tables; easy but not ideal for a vectorized hot loop. `noise-functions` uses f32 and static hashes/tables, MIT/Apache, optional nightly SIMD; good minimal dependency. `simdnoise` is runtime-SIMD and fast for bulk fills, but has larger API/features; use for grid, not per-flake point. `fastnoise-lite`/`fastnoise2` are fine but C++ FastNoise2 build is overkill for 150 scalar flakes.

**Benchmarks table (reported, not re-run):**
| Library / config | Workload | Result |
|---|---|---|
| FastNoise Lite C++ scalar [S31] | 1M points | 3D Value 64.13 M/s; 3D Perlin 47.93; 2D Value 114.01; 2D Perlin 92.83 |
| FastNoise2 AVX2 [S32] | 1M points | 3D Value 494.49 M/s; 3D Perlin 261.10; 2D Value 776.33; 2D Perlin 624.27 |
| `simdnoise` Rust [S33] | 2D 3840×2160 FBM 3 oct | scalar 888 ms, SSE2 225, SSE4.1 186, AVX2 108 |
| `simdnoise` Rust [S33] | 3D 128³ Cellular | scalar 1400 ms, SSE2 128, SSE4.1 94, AVX2 47 |
| `noise` Rust 2D Perlin [S37] | microbenchmark | 13 ns table, 23–28 ns TEA hash |
| Wavelet noise [S7] | G4 1.4 GHz | 0.81 µs/eval (vs 1.06 µs Perlin) |

**Crate licenses:** `noise`: Apache-2.0/MIT; `simdnoise`: Apache-2.0/MIT; `noise-functions`: MIT OR Apache-2.0; `fastnoise2` Rust wrapper: MIT; `fastnoise-lite`: MIT; `wide`: Zlib OR Apache-2.0 OR MIT [crate metadata; repos in Sources]. All are MIT-compatible for this project. The `GodOfWarWindSimulation` repo/shader code is MIT [S17]; bitangent repo MIT [S4]; paper/blog text is not code—write your own implementation.

---

### 2.8 Settling / depth response details

**Order-of-magnitude map for the overlay:** visible eddy turnover ~0.5–2 s; choose τ_p:
- far/small flakes: 0.03–0.08 s → St ~0.02–0.16, follow wind, weak clustering;
- mid: 0.1–0.2 s → St ~0.05–0.4, visible lag/overshoot;
- near/large flakes: 0.2–0.4 s → St ~0.1–0.8, strong lag, centrifugal drift, faster terminal fall.
These are tunable; actual snow St can reach ~1 (field data [S29]), but for a calm decorative overlay stay mostly below ~0.5 to avoid obvious depletion near vortices. If you use `τ_p` tied to gravity, near/large flakes fall faster (terminal velocity `v_t=τ_p g`); if you want independent fall-speed control, decouple `v_terminal` from `τ_p` but then it is no longer physical.

**Maxey–Riley context:** Full equation includes added mass, pressure gradient, Basset history, Faxén corrections; for snow/air with density ratio ~1000, the drag + gravity terms dominate. The snow paper cites Maxey & Riley 1983 and characterizes snow with τ_p and St; we do not need the full equation. The first-order drift `-τ_p (u·∇)u` is enough for visual inertial effects. Label it as an approximation; don't let it reverse the wind or generate velocity beyond base+flutter.

**Preferential sweeping visual:** Snow clusters on the downward side of eddies and falls faster there [S29]. If you use the drift term, it emerges naturally: in a vortex, particles are pushed outward; those on the downwind/downward side get carried downward. If you don't want to compute grid acceleration, a cheap proxy is to add a small downward force proportional to `τ_p * |ω|` or local speed gradient, but that is ad hoc; prefer the grid drift or no correction. Do not add divergence to the wind to fake clustering; keep the wind div-free and let inertia do it.

**Crossing trajectories:** Occurs when `v_terminal / u_rms` is not small, i.e. the particle samples different eddies along its fall path. Our Lagrangian wind sampling at the moving flake already implements this; if wind is from a coarse grid, ensure the grid's spatial variation is good enough (64×36) and update ≥4 Hz. If wind is a time-frozen tile scrolled at constant speed, fast-falling flakes still cross it, but the lack of eddy evolution may understate the effect; add slow OU amplitude modulation or grid time slices.

---

## 3. Dead ends and myths

1. **"Bitangent/DeWolf noise is a cheaper 2D curl noise."** It is not a 2D vector method; in 2D the cross product of two gradients is a scalar out-of-plane component, while 2D curl noise already needs only one scalar streamfunction. Bitangent saves one gradient in 3D/4D (two gradients instead of three for curl noise), but in 2D it either collapses to a scalar or adds an unnecessary second noise for no benefit [S1][S2][S3].
2. **"Perlin/value noise is divergence-free in 2D if you use two offsets."** No. Per-component noise has `div≈curl` in RMS and many sinks [S1]; only curl/streamfunction construction gives zero divergence. `Improving Curl Noise` also notes that the divergence-free property only holds if the potential is at least C2 and the derivatives are actually consistent; finite-difference approximations with a bad epsilon can break it or add artifacts [S2][S1].
3. **"Flow noise (Perlin & Neyret) is a particle wind field."** It is a texture/flow *appearance* method with rotating gradients and pseudo-advection; Bridson explicitly notes it cannot drive moving particle systems directly or handle solid geometry [S1][S5]. It can be adapted as a streamfunction (using its rotating Perlin gradients), but that is our adaptation, not the paper's use.
4. **"Wavelet noise is faster and simpler."** On modern hardware, wavelet noise's band-limited evaluation (27 coefficients in 3D, 8 MB tile) is far heavier than a lattice hash; its 2005 speed comparison was against RenderMan Perlin, not modern SIMD noise. It also has no time dimension or divergence-free property by itself [S7].
5. **"4D spectral synthesis / Stam–Fiume is a cheap per-flake wind."** It requires a 4D periodic lattice (O(N^4) memory/time) and cannot respect arbitrary windows; great for offline tiled background or research, wrong for per-flake point queries at 1080p [S1][S8].
6. **"A 2D Stokeslet is a cheap drag kernel."** Its velocity grows logarithmically at infinity and diverges at the point force (Stokes paradox); the regularized version only fixes the origin. Use zero-net-force dipoles or Lamb–Oseen vortex pairs [S30].
7. **"Stable Fluids at 64×36 is trivially cheap because the flop count is small."** The 2007 CPU implementation of the full algorithm ran 74 Hz at 64² on a 3 GHz Xeon, i.e. >13 ms/step; bandwidth/latency and Gauss–Seidel iterations dominate. At 64×36 scaled that is ~7.6 ms/step unoptimized, and even a 10 Hz update can exceed the entire current animation budget; an optimized kernel can be much faster, but benchmark before committing [S15].
8. **"God of War skipped pressure, so we can copy that and still have incompressible obstacle flow."** God of War's shipped grid intentionally drops pressure; it looks good for foliage/particles but the velocity is not divergence-free and solid cells need other handling [S16]. If you need exact no-penetration/divergence, keep the streamfunction ramp or add projection.
9. **"The Mexican hat gust is a good continuous wind loop."** It is a single 10.5 s IEC transient; repeating it on a timer is periodic and unnatural. Use it as a rare event layered on OU noise; shorten duration for screen scale if needed [S28].
10. **"Euler integration of a divergence-free field preserves density."** False: explicit Euler expands/contracts area by `1+h² det(∇u)`; for rotation it expands by `1+(ωh)²` every step [S13]. Use midpoint/RK2 or accept slow drift; don't blame the wind field alone.
11. **"Portable SIMD with `std::simd` is available on stable Rust."** As of the current std docs it is still nightly-only (`portable_simd`, #86656) [S41]; use `wide`, explicit runtime-dispatched intrinsics, or `simdnoise`. Also `wide` has no runtime detection; `-C target-cpu=native` binaries may crash on older CPUs [S38].
12. **"A table lookup is always faster than a hash."** In scalar Rust, permutation tables can be faster (13 vs 23–28 ns in one microbenchmark [S37]), but gathers kill SIMD throughput and tables can add directional bias; for vectorized/bulk noise use arithmetic hashing. Conversely, TEA/XTEA-style cryptographic hashes are overkill; a simple multiply/xor finalizer is enough.

---

## 4. Obscure gems

- **Ghost of Tsushima "vorticles"** [S20]: the clearest published description of wind as a small array of invisible analytic emitters (position, orientation, radius, local vector, sphere axes) summed brute-force over hundreds; plus the height-map look-ahead lift for particles. This is a better fit for our pointer/window interactions than a full fluid solve. The article is a GDC 2021 talk write-up; the GDC slides themselves only show "Vector + Noise + Vorticles (+ Displacement)" [S19].
- **SaberZG's MIT reverse-engineered God of War wind system** [S17] with exact motor kernels (directional, omni, vortex, moving capsule), diffusion factor 0.00335, fixed-point 1/4096, forward+reverse advection; `vidar.games` ports it to WebGL2 and measures decay 0.33→0.05 in 7 s, zero in 17 s with no motors [S18]. Great reference implementation for a tiny no-pressure wake grid, with MIT licensing compatible with this project.
- **Bitangent noise blog + code** [S3][S4]: practical implementation of DeWolf's cross-product noise, with 3D/4D benchmark table and PCG hash; notes the exact formula and the fact that it is 30 % more expensive than simplex but much cheaper than two independent gradient evaluations. Useful 3D reference if the project ever adds a depth/3D effect.
- **`Improving Curl Noise` (SIGGRAPH Asia 2025)** [S2]: modern proof that `n`-dimensional DFVN is the cross product of n−1 gradients, exact 2D specialization, numerical examples of Euler drift, and boundary-respecting DFVN using an implicit function (distance field) as one of the gradients. Good if you want obstacle-aware 3D noise later; in 2D the simple ramp is enough.
- **MySimulator curl-noise article** [S13]: unusual because it gives a closed-form numerical demonstration of Euler area expansion in a divergence-free rotation (ω=2, dt=0.1 → radius 1.2167 after 1 s) and an explicit table of step-size error. Rare among graphics blogs and directly relevant to clumping.
- **Perlin & Neyret's original SIGGRAPH sketch** [S5][S6]: rotating lattice gradients + structure memory pseudo-advection; a compact 2-page recipe, far more specific than most secondary summaries.
- **`noise-rs` issue #180** [S37]: a real (if informal) Rust benchmark of permutation-table vs TEA hash (13 ns vs 23–28 ns per 2D Perlin) and a useful discussion of why table hashes can have directional bias. Better than generic "use a fast hash" advice.
- **Cook & DeRose wavelet noise paper** [S7]: includes complete 3D evaluation C code, timings, and a clear explanation of why 3D noise on a 2D slice loses band-limitedness; a great reference for any future texture/turbulence surface work.
- **The snow-settling field study (2021)** [S29]: actual atmospheric snow measurements: τ_p 1.7–20 ms, Kolmogorov time 19.4 ms, St≈0.09–1.01, concentration on the downward side of vortices, mean settling ~7× terminal velocity; rare hard data for snow rather than generic dust/tracer assumptions.
- **Solids' 2001/2003 course notes:** Stam's GDC 2003 paper includes complete C code with boundary handling and internal obstacles; Kim's hardware-aware paper gives exact flop/bandwidth counts and measured 2D/3D frame rates for the same algorithm, letting you budget before coding [S14][S15].

---

## 5. Sources

Each entry is labelled **[read]** (I fetched and read the content), **[abstract]** (fetched abstract/API metadata only), or **[snippet]** (search result/secondary only). All URLs were live on fetch; access dates 2026-12-31.

- [S1] **Bridson, Hourihan & Nordenstam 2007, "Curl-Noise for Procedural Fluid Flow"** — [read]. https://www.cs.ubc.ca/~rbridson/docs/bridson-siggraph2007-curlnoise.pdf — 2D/3D curl formulas, streamfunction, Perlin sinks/gutters quote, finite-difference epsilon 1e-4, boundary ramp eq. 4, amplitude modulation on ψ, moving rigid potential eq. 6, vortex primitive eq. 7, conclusions on Fourier synthesis.
- [S2] **Bærentzen, Martínez, Frisvad & Lefebvre 2025, "Improving Curl Noise"** — [read]. https://www.imm.dtu.dk/~jerf/papers/dfvn_lowres.pdf — nD DFVN as cross product of gradients, 2D specialization, proof, Euler/reprojection discussion, boundary-bounded DFVN, Fig. 1 stream curves, statement about no sinks/sources.
- [S3] **atyuwen, "Fast Divergence-Free Noise Generation in Shaders" (Bitangent Noise)** — [read]. https://atyuwen.github.io/posts/bitangent-noise/ — DeWolf attribution, identities, code, GPU performance table (simplex vs bitangent), CC BY-NC 4.0 article.
- [S4] **atyuwen/bitangent_noise GitHub repo** — [read]. https://github.com/atyuwen/bitangent_noise and https://github.com/atyuwen/bitangent_noise/blob/main/README.md — MIT license, particle-system image, shadertoy, benchmark table.
- [S5] **Perlin & Neyret 2001, "Flow Noise" publication page + sketch PDF** — [read]. https://evasion.inrialpes.fr/Publications/2001/PN01/ and https://evasion.inrialpes.fr/Publications/2001/PN01/sketch_col.pdf — rotating gradients, pseudo-advection with structure memory, limitation to textures.
- [S6] **Perlin & Neyret, "FlowNoise" technical-sketch HTML** — [read]. https://mrl.cs.nyu.edu/~perlin/flownoise-talk/ — swirling trick, fake advection, goal of one evaluation.
- [S7] **Cook & DeRose 2005, "Wavelet Noise"** — [read]. https://www.csie.ntu.edu.tw/~cyy/courses/rendering/papers/Cook2005WN.pdf — band-limited construction, 27-coefficient 3D eval, 8 MB tile, 0.81 µs vs 1.06 µs timing, code.
- [S8] **Stam & Fiume 1993, "Turbulent Wind Fields for Gaseous Phenomena"** — [read]. https://ohiostate.pressbooks.pub/app/uploads/sites/45/2017/09/stam-fiume.pdf — 4D inverse FFT synthesis, incompressible spectrum, Kolmogorov E_K, temporal spread G_k, periodicity, large/small scale split.
- [S9] **Shinya & Fournier 1992, "Stochastic Motion—Motion Under the Influence of Wind"** — [abstract via Crossref]. https://doi.org/10.1111/1467-8659.1130119 — wind model from power spectrum/autocorrelation, cascade wind/dynamics/deformation.
- [S10] **Fung, Hunt, Malik & Perkins 1992, "Kinematic simulation of homogeneous turbulence by unsteady random Fourier modes"** — [abstract via Crossref]. https://doi.org/10.1017/S0022112092001423 (also thesis abstract at https://www.repository.cam.ac.uk/items/81e8cc59-eb11-4d6f-9965-e7563f18dc99) — 38–1200 random Fourier modes, continuity, Kolmogorov spectra, large eddies advect small eddies.
- [S11] **Rosales & Meneveau 2006, "A minimal multiscale Lagrangian map approach to synthesize non-Gaussian turbulent vector fields"** — [abstract via Crossref]. https://doi.org/10.1063/1.2227003 — Fourier random-phase initial field, Lagrangian map deformation, divergence-free enforcement.
- [S12] **Smash, "a thoroughly modern particle system"** — [read]. https://directtovideo.wordpress.com/2009/10/06/a-thoroughly-modern-particle-system/ — demoscene particle system; 3D grid too limited/slow, switched to layered curl noise; million-particle GPU setup.
- [S13] **MySimulator, "Curl noise for particle animation: how divergence-free motion works"** — [read]. https://www.mysimulator.uk/articles/curl-noise-divergence-free-particle-euler-drift/ — worked Euler area/radius expansion example, finite-difference and boundary warnings, particle density discussion.
- [S14] **Stam 2003, "Real-Time Fluid Dynamics for Games"** — [read]. https://www.dgp.toronto.edu/public_user/stam/reality/Research/pdf/GDC03.pdf — complete C code for semi-Lagrangian advection, Gauss–Seidel diffusion/projection (20 iterations), boolean internal boundaries requiring 2 cells thickness, boundary set_bnd.
- [S15] **Kim 2008, "Hardware-Aware Analysis and Optimization of Stable Fluids"** — [read]. https://mat.ucsb.edu/Publications/tkim_hardware_fluids.pdf — flop/bandwidth formulas `(56+16I)N²`, `(38+12I)N²` floats, measured CPU 64² 74 Hz (Xeon 5100), internal notes on advection/cache.
- [S16] **Renard 2019, "Wind Simulation in God of War" (GDC slides with transcript)** — [read]. https://media.gdcvault.com/gdc2019/presentations/Renard_Rupert_Wind_Simulation.pdf (GDC page https://gdcvault.com/play/1026404/Wind-Simulation-in-God-of) — 3-tier wind, 32×16×32 volume, 5 diffusion iterations, forward+reverse advection, pressure scrapped, motors: directional/omni/vortex/moving/cylinder, ~0.1 ms GPU time, Beaufort scale.
- [S17] **SaberZG, `GodOfWarWindSimulation` (Unity compute-shader port, MIT)** — [read]. https://github.com/SaberZG/GodOfWarWindSimulation (exact files read: `WindSystem/ComputeShaderVersion/ComputeShader/WindSimulationInclude.hlsl`, `WindMotorVelocityCS.compute`, `WindAdvection.compute`, `WindDiffusion.compute`, `WindManager.cs`) — motor kernels, fixed-point 1/4096, diffusion/advection shaders, MIT license.
- [S18] **vidar.games, "Wind field simulation"** — [read]. https://vidar.games/posts/wind-field-simulation/ — WebGL2 port of God of War grid, 32×16×32, diffusion factor 0.00335 ×3 passes, motors, forward/reverse advection, decay 0.33→0.05 in 7 s / zero in 17 s, 7 passes at 60 Hz, MIT source attribution.
- [S19] **Rockenbeck 2021, "Blowing from the West: Simulating Wind in Ghost of Tsushima" (GDC slides)** — [read]. https://media.gdcvault.com/GDC+2021/Rockenbeck-Bill-Blowing+from+the+West.pdf (GDC page https://gdcvault.com/play/1027124/Blowing-from-the-West-Simulating) — wind model Vector + Noise + Vorticles; particle/foliage/cloth slides.
- [S20] **Game Developer, "Using vorticles to simulate wind in Ghost of Tsushima"** — [read]. https://www.gamedeveloper.com/design/using-vorticles-to-simulate-wind-in-i-ghost-of-tsushima-i- — quotes: main vector + time-varying Perlin magnitude + curl noise; vorticles (position, orientation, radius, vector, local sphere axes), brute-force hundreds; height-map samples in front of particles to add upward velocity over terrain.
- [S21] **Wikipedia, "Lattice Boltzmann methods"** — [read]. https://en.wikipedia.org/wiki/Lattice_Boltzmann_methods — D2Q9 lattice vectors/weights, BGK collision, equilibrium, streaming, algorithm.
- [S22] **Wikipedia, "Aerodynamic potential-flow code"** — [read]. https://en.wikipedia.org/wiki/Aerodynamic_potential-flow_code — panel methods as source/sink/vortex/doublet panels, inviscid/irrotational/steady assumptions, wake modeling.
- [S23] **Wikipedia, "Lamb–Oseen vortex"** — [read]. https://en.wikipedia.org/wiki/Lamb%E2%80%93Oseen_vortex — `vθ=Γ/(2πr)(1-e^{-r²/4νt})`, `ωz` formula, core spreading.
- [S24] **Wikipedia, "Log wind profile"** — [read]. https://en.wikipedia.org/wiki/Log_wind_profile — log profile formula, von Kármán constant, roughness length ranges, displacement.
- [S25] **Wikipedia, "Ornstein–Uhlenbeck process"** — [read]. https://en.wikipedia.org/wiki/Ornstein%E2%80%93Uhlenbeck_process — SDE, stationary process, numerical simulation relation to AR(1).
- [S26] **Wikipedia, "von Kármán wind turbulence model"** — [read]. https://en.wikipedia.org/wiki/Von_K%C3%A1rm%C3%A1n_wind_turbulence_model — longitudinal/lateral/vertical PSD formulas, spatial-to-temporal conversion, spectral factorization mention.
- [S27] **Gawronski 2002, "Three Models of Wind-Gust Disturbances for the Analysis of Antenna Pointing Accuracy" (JPL IPN Progress Report 42-149)** — [read]. https://ipnpr.jpl.nasa.gov/progress_report/42-149/149A.pdf — Davenport PSD formula, κ, α=√(6κ), 4th-order analog filter and 0.02 s digital filter coefficients.
- [S28] **Simis Ashes docs, "IEC extreme events"** — [read]. https://www.simis.io/docs/wind-iec-extreme-events — exact IEC EOG/Mexican-hat formula, T=10.5 s, α=0.2, V_gust definition, EDC/EWS context.
- [S29] **Li, Abraham, Guala & Hong 2021, "Evidence of preferential sweeping during snow settling in atmospheric turbulence"** — [read]. https://arxiv.org/abs/2109.04662 (HTML https://arxiv.org/html/2109.04662v1) — snow St 0.09–1.01, τ_p 1.7–20 ms, τ_η 19.4 ms, preferential concentration downward side of vortices, ~7× mean settling vs terminal velocity; CC BY 4.0.
- [S30] **Maxian & Strychalski 2019, "2D force constraints in the method of regularized Stokeslets"** — [read]. https://arxiv.org/pdf/1806.07288 — 2D Stokeslet log formula eq. 8, regularized version eq. 6, 2D Stokes paradox/net force issue.
- [S31] **Auburn, FastNoiseLite README** — [read]. https://github.com/Auburn/FastNoiseLite/blob/master/README.md — 2D/3D million-points/s table (FastNoise Lite, FastNoise2 AVX2, libnoise, stb), MIT license.
- [S32] **Auburn, FastNoise2 README** — [read]. https://github.com/Auburn/FastNoise2/blob/master/README.md — SIMD node graph, native SIMD levels, same comparison table, Rust/other bindings, MIT badge.
- [S33] **jackmott/rust-simd-noise (`simdnoise`) README** — [read]. https://github.com/jackmott/rust-simd-noise — Rust Criterion 2D 4K FBM and 3D Cellular benchmark table (scalar/SSE2/SSE4.1/AVX2), runtime SIMD engines, f32/f64, license Apache/MIT.
- [S34] **bluurryy/noise-functions README** — [read]. https://github.com/bluurryy/noise-functions — f32, static permutation tables/hashing, no per-instance table cost, optional nightly `nightly-simd`, MIT/Apache license.
- [S35] **noise-functions `src/base/value.rs` and `src/from_fast_noise_lite.rs`** — [read]. https://raw.githubusercontent.com/bluurryy/noise-functions/main/src/base/value.rs and https://raw.githubusercontent.com/bluurryy/noise-functions/main/src/from_fast_noise_lite.rs — value noise implementation, hash primes, hash mix and `value2/value3` formulas.
- [S36] **Razaekel/noise-rs README** — [read]. https://github.com/Razaekel/noise-rs — library overview, f64/permutation-based design; Apache/MIT.
- [S37] **noise-rs issue #180, "TEA/XTEA Hashing instead of Permutation Table"** — [read]. https://github.com/Razaekel/noise-rs/issues/180 — microbenchmark comment 13 ns vs 23–28 ns for 2D Perlin, permutation-table directional bias discussion.
- [S38] **Lokathor/wide README** — [read]. https://github.com/Lokathor/wide — portable wide SIMD types, `target-cpu=native` requirement, no runtime detection warning, rust-version, licenses.
- [S39] **Lemonzyy/fastnoise2-rs README** — [read]. https://github.com/Lemonzyy/fastnoise2-rs — safe Rust wrapper for FastNoise2, CMake/C++17 build, uniform grid generation example, MIT license.
- [S40] **crates.io metadata (versions, repositories, licenses)** — [read]. https://crates.io/crates/noise, https://crates.io/crates/simdnoise, https://crates.io/crates/noise-functions, https://crates.io/crates/fastnoise2, https://crates.io/crates/fastnoise-lite, https://crates.io/crates/wide — current version/license/repository for each crate.
- [S41] **The Rust standard library `std::simd` docs** — [read]. https://doc.rust-lang.org/std/simd/index.html — confirms portable SIMD is still a nightly-only experimental API (`portable_simd`, #86656).
- [S42] **DeWolf 2005, "Divergence-Free Noise"** — [snippet]. Original CiteseerX PDF was unavailable/429 from this environment; attribution and cross-product formula verified through [S2] and [S3]. CiteseerX link from those papers: https://citeseerx.ist.psu.edu/viewdoc/download?doi=10.1.1.93.7627&rep=rep1&type=pdf — do not quote beyond what [S2]/[S3] state.
- [S43] **INNWIND.EU poster, "Towards spatially constrained gust models"** — [read]. https://www.innwind.eu/-/media/8602741b0fcb4003b4af237b1de53bab.pdf — states IEC extreme operating gust is a deterministic transient based on the Mexican-hat wavelet, uniform over rotor (useful confirmation of shape naming; exact equation comes from [S28]).
