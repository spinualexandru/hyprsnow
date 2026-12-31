# Avalanching, digging and granular solvers — what to do when the pile is disturbed

Scope: 1D height-field slope limiting, two-layer rolling models, hysteresis, cohesion/fracture, pointer digging, thrown snow, and fixed-timestep scheduling. The program is a 1D row of 4 px columns per window edge with slope limit `s = 0.7`, a per-frame Gauss–Seidel limiter scaled by `min(10*dt, 0.5)`, a pointer that multiplies columns inside 14 px by a decay factor, and round clumps that vanish on landing.

Source labels: **[read]** = I opened the paper/page/transcript and read the relevant text; **[abstract]** = only the abstract/description; **[snippet]** = search/API metadata only. Mathematical results marked *own derivation* are mine and are stated as such.

---

## 1. Top findings

### 1. Replace the per-frame limiter with an upwind two-layer rolling-layer solver (Hadeler–Kuttler), with a fixed small timestep

**What it is.** Two coupled 1D fields: static snow height `u_i` and the height `m_i` of the mobile/rolling layer. The rolling-layer grains move downhill with horizontal velocity proportional to the surface slope and are exchanged with the static layer: slopes above the repose slope erode `u` and feed `m`; subcritical slopes deposit `m` back into `u`. This is the Hadeler–Kuttler (HK) two-layer model [F6], closely related to BCRE [F7][F8] and discussed mathematically alongside Prigozhin's sandpile variational inequality [F2][F3].

**Why it matters here.** It turns the avalanche from an invisible, dt-scaled diffusion into a finite-speed front that visibly runs down the slope; it conserves mass by construction (flux form); it relaxes a 300 px cliff in a controlled number of seconds rather than hundreds of frames; and it fits the existing 1D height field exactly (two `f32` arrays per row). The current pointer can simply inject rolled mass or remove static mass.

**Recipe** (full pseudo-code in §2.2):
- State: `u[i]` static snow (px), `m[i]` mobile snow equivalent height (px).
- Face velocity from height difference: `v = -beta * (u[i+1] - u[i])` in columns/s (downhill; sign flips with x).
- Upwind flux: `F = v * (v > 0 ? m[i] : m[i+1])`.
- Exchange: `E_i = gamma * (alpha - |slope_i|) * m[i]`, with `slope_i = (u[i+1] - u[i-1])/2` in px per column. `u_i += dt*E_i`; `m_i += dt*(-(F_{i+1/2}-F_{i-1/2}) - E_i)`.
- Hysteresis: treat `alpha = tan(theta_stop)` as the exchange slope, and seed `m` only when `|slope| > alpha_start = tan(theta_start)` (see finding 6).
- Suggested starting parameters for 4 px columns: `alpha ≈ 0.60–0.68` (31–34°), `alpha_start ≈ 0.78–0.85` (38–40°), `beta ≈ 100 columns/s` (at slope 1; avalanche speed `beta*alpha ≈ 60–70 columns/s ≈ 240–280 px/s`), `gamma ≈ 15–25 s⁻¹`, fixed `dt = 1/120 s`, `dx = 1` column.
- Stability: upwind CFL `dt * max|v| / dx ≤ 0.5–0.8`; exchange `dt * gamma * max(|alpha - slope|) < 1` (use a slope cap); if you add explicit diffusion `D`, also `dt ≤ dx²/(2D)`. Finzi Vita's explicit HK test used `dt = 0.005` with `dx = 0.01` (CFL 0.5) and `beta = gamma = alpha = 1` in scaled units [F2]. Keep velocities capped (`|u[i+1]-u[i]| ≤ 1.5*alpha`) so a cut cliff does not create an unstable face velocity before the first erosion step.

**Expected effect.** Visible avalanche front that travels at ~250 px/s; any cliff becomes a slope plus a moving cap; no arbitrary "relaxation rate"; exact mass conservation in the interior; easy to seed only on truly over-steep slopes.

**Effort.** Medium (about 60–100 lines on CPU, one pass forward, one flux pass). **Risks.** Parameter tuning (`beta`, `gamma`, slope caps); too-low `gamma` gives a long-lived rolling layer, too-high `gamma` makes it stop almost instantly; open boundaries (screen edges) need an explicit decision to spill or reflect. An upwind scheme is first-order diffusive, which actually helps keep fronts smooth at 4 px columns.

**Sources:** [F6], [F2], [F3], [F7], [F8].

---

### 2. For an exact, order-independent, mass-conserving repose target, solve the sandpile projection with a tridiagonal ADMM (about 50–150 O(n) iterations)

**What it is.** Prigozhin's sandpile model characterizes the static equilibrium after avalanching as the least-squares projection of the height profile onto the convex set of slope-limited, nonnegative profiles with the same mass:
`g = argmin ||g - h||²` subject to `|g_{i+1} - g_i| ≤ s`, `g_i ≥ 0`, `Σg = Σh`.
The continuous model and its variational inequality are in [F2][F3][F4]; the dual formulation is in [F4][F5]. I did not find a simple one-pass O(n) exact algorithm for the mass-constrained, nonnegative case, so I derived and tested an ADMM solver on the 1D problem (*own derivation, prototype tested in Python*).

**Why it matters here.** It gives the physically correct long-time equilibrium that the current left-to-right Gauss–Seidel sweeps only approximate (and bias asymmetrically). It preserves mass to machine precision at every iteration and nonnegativity by projection. Run it when a row is dirty, or as a "settle" target; either snap to `g` or blend toward it with a fixed time constant. It is independent of pile height (a 300 px cliff and a 10 px cliff take the same number of iterations).

**Recipe** (pseudo-code in §2.1):
- Let `D` be forward differences, `(Dg)_i = g_{i+1}-g_i`. Split `z = g` (nonnegative cone) and `w = Dg` (box `[-s,s]`).
- Parameters that converged well: `rho1 = 2`, `rho2 = 8`.
- Each iteration:
  1. Solve `A g = rhs` with `A = (1+rho1)I + rho2 DᵀD` (tridiagonal: diagonal 11 at ends and 19 in the interior, off-diagonal -8) and then subtract the constant `λ` that makes `Σg = M`; both need only two Thomas solves (`A⁻¹ rhs` and `A⁻¹ 1`), O(n).
  2. `z = max(0, g + u)`; `u += g - z`.
  3. `w = clamp(Dg + v, -s, s)`; `v += Dg - w`.
- Initialise `z = max(h,0)`, `w = clamp(Dh,-s,s)`, `u = v = 0`.
- Stop when `max|Dg| ≤ s + 1e-4` and `max|Δg| < 1e-4` (or run a fixed 100–150 iterations for deterministic timing).

**Verification I ran.** On 15 random 8-cell cases the projection matched a reference Dykstra projection to `≤ 4.5e-5` after 200 iterations; for n=480, s=0.7, a 300 px point spike plus a 110-cell blob reached a stable `max slope = 0.700`, same mass, no negative cells within 100–150 iterations, with `rho1=2, rho2=8`. A random 100–200 px profile was still at `max slope = 0.7178` at 150 iterations, so either iterate to tolerance or follow with 1–2 pair-toppling sweeps. Cost per iteration is O(n): about 2 Thomas solves plus a few vector combinations (~20n flops), roughly 0.2 Mflops for n=480, 100 iterations — likely tens to a few hundred microseconds in Rust, but measure on target.

**Expected effect.** No height-dependent convergence; symmetric profiles stay symmetric; mass and nonnegativity are guaranteed; can be used as the target for a smooth `h += (1-exp(-dt/tau))(g-h)` animation (`tau ≈ 0.15–0.3 s`) so the pile still visibly relaxes but always ends at the exact stable profile. Both `h` and `g` have the same mass, so the convex blend preserves mass; if both are nonnegative, so is the blend.

**Effort.** Medium (roughly 80 lines with Thomas solver); **risk.** More code than pair toppling, must be clear about the mean-constraint projection; a snap (rather than blend) can look like a global teleport rather than a local avalanche, so use the rolling layer for the visible front.

**Sources:** formulation [F2][F3][F4][F5]; algorithm and test are own work.

---

### 3. Immediate minimal fix: stop scaling the slope pass by dt; run full half-excess sweeps at a fixed count per fixed step, and do not mistake a cone distance transform for a mass-conserving solver

**What it is.** The existing rule (move half the excess of a violating pair) is a valid local projection when applied fully. The current code multiplies it by `min(10*dt, 0.5)` (~0.167 at 60 fps), which is why a cliff needs hundreds of frames. Running alternating left→right and right→left sweeps with the full half-excess is mass-conserving and O(n) per sweep. Separate from this, the O(n) distance transform / lower-envelope-of-cones operator from [F1] is elegant but does **not** conserve mass.

**Recipe and measured convergence** (my test, Python/NumPy):
```
for sweep in 0..K:
  for i in 0..n-2:            // and then reverse on the second half of the sweep
    d = h[i+1] - h[i]
    if d > s:   e = 0.5*(d - s); h[i] += e; h[i+1] -= e
    elif d < -s: e = 0.5*(-d - s); h[i] -= e; h[i+1] += e
```
- For n=480, s=0.7, a single 300 px column took **206 full sweeps** (both directions) to reach `max slope ≤ 0.7001`; a 50 px column took 41 sweeps; a 10 px column 11 sweeps. At ~2*(n-1)=958 edge visits per sweep, 206 sweeps is ~197k edge updates **for that row, once** — much cheaper than 200 frames of all rows.
- Run a fixed `K = 16–32` sweeps per 60/120 Hz fixed step (not per render frame). Then a 300 px cliff visibly collapses over ~7–13 steps (0.12–0.22 s), and 30/60/144 fps get the same result because the count is per fixed step.
- This order-biased sequential rule is stable but **not the L2 projection**: a 3-cell `[0,10,0]` with s=1 ends at `[4.333,3.333,2.333]` instead of the symmetric exact projection `[3,4,3]`; alternating the starting direction did not remove that bias. Use ADMM (finding 2) if symmetry/equilibrium matter, or randomize/alternate the sweep pattern per row to hide the bias.
- **Cone envelope O(n) (not mass-conserving):** `lo_i = min_j(h_j + s|i-j|)` is the greatest s-Lipschitz profile below `h`; `hi_i = max_j(h_j - s|i-j|)` is the least s-Lipschitz profile above `h`. Both are computed in two passes O(n) (pseudo-code in §2.1). `lo` removes mass (it clips peaks without putting the material anywhere); `hi` adds mass. They are useful for clamping a rendering/support envelope or warm-starting a solver, not as the avalanche operator. The Felzenszwalb–Huttenlocher paper gives O(n) lower-envelope algorithms for distance transforms / min-convolutions [F1]; for the pure cone (L1) the two-pass scan below is all that is needed.

**Expected effect.** Removing the dt scaling alone gives an immediate ~6× speed-up at 60 fps; fixed 16–32 full sweeps per step makes cliffs relax in a few fixed steps with exact mass conservation. **Effort.** Low (small change to existing loop). **Risks.** Order bias/asymmetry; may converge slowly (200+ sweeps) for pathological tall cliffs, so cap per-step work and let the rolling layer handle the rest.

**Sources:** [F1] for O(n) min-convolution; convergence/order bias are my own tests. The projected-diffusion scheme in [F2] is the published local-projection relative, and it also needs N to N² iterations.

---

### 4. Pointer digging: convert the removed volume into two normalized side berms (or clumps), with a compression fraction and velocity bias — never a plain decay multiplier

**What it is.** Sumner, O'Brien & Hodgins' displacement stage cuts the columns in contact with a rigid object and distributes the displaced material to the nearest non-contacting columns (the first ring), then erodes slopes [F19]. In 1D, the first ring is two side berms. Alvarado et al. give a clean compression/lateral split from Poisson's ratio: lateral volume fraction is `2*nu_eff` of the swept volume; the rest is compression [F20]. The open-source Unity project Loam does exactly this kind of dig/scoop/blast + granular slumping and reports practical numbers [F21].

**Why it matters here.** It fixes the two obvious visual lies in the current pointer: a 14 px vertical-walled trench cut with the material disappearing, and clumps that vanish on landing. It makes the snow look pushed and heaped, and it gives the rolling-layer solver something physical to do.

**Recipe** (see §2.5 for the full kernel):
- For each column inside the pointer disk of radius `R`, compute the vertical overlap length `ov_i` between the snow interval `[ground_y - h_i, ground_y]` and the disk chord `[p_y - a_i, p_y + a_i]`, `a_i = sqrt(R² - (x_i-p_x)²)`. New height is `h_i = max(0, h_i - ov_i)` (the snow under the pointer is removed from the top; a real dig carves the top of the column).
- Geometric cut volume: `V_cut = dx * Σ w_i * ov_i` where `w_i` is a horizontal coverage weight (1 inside, fractional at edges).
- Lateral displaced volume: `V_lat = p * V_cut`, with `p ≈ 2*nu_eff`. Practical values: fresh loose snow `p ≈ 0.4–0.6`, packed snow `p ≈ 0.2–0.3`, slush `p ≈ 0.05–0.1`, dry sand/petals `p ≈ 0.9–1.0`. The remaining `(1-p)V_cut` is compaction in place (track density if you need a mass audit; otherwise set `p=1` so visual volume is exactly conserved).
- Berm kernel: put `V_lat` on columns outside the contact set, normally the nearest 3–5 columns on each side, weights `K(d) ∝ exp(-d²/(2σ²))`, `σ ≈ 6 px` (1.5 columns), truncated at `3σ`. Normalize the discrete weights to sum to 1. Bias the left/right split by pointer velocity: `b = clamp(vx / 600, -0.75, 0.75)`, right share `(1+b)/2`, left share `(1-b)/2`. If one side is blocked (screen edge), send its share to the other side or throw it.
- Add `V_lat * K_i / dx` to the berm columns. Invariant: `dx*Σh + Σ(clump area) + compaction reservoir = const`.
- If pointer speed `|vx|` is high, or the user wants spray, route a fraction `f_throw = clamp((|vx|-300)/900, 0, 0.6)` of `V_lat` into clumps with launch velocity (finding 5) instead of the berms. Slow press → mostly berms/compaction; fast sweep → berms + clumps.
- For petals/leaves, lower the compaction fraction (p→1, no compression), increase berm width (`σ ≈ 10–12 px`), and lower the effective repose slope.

**Expected effect.** Pointer becomes a snowplough/scoop instead of an eraser: an obvious depression with raised shoulders, biased in the swipe direction; high-speed swipes throw snow. **Effort.** Medium (kernel + bookkeeping). **Risks.** Spiky berms if σ is too small (use ≥1.5 columns and let the limiter smooth); double-counting if the overlap is applied both to height reduction and compaction; if `p<1`, visual volume decreases, so either store a compaction/density value or explain it as densification.

**Sources:** [F19] displacement-to-first-ring and compression; [F20] Poisson lateral-vs-compression model; [F21] implementation/performance reference.

---

### 5. Thrown snow: clumps must carry area, return it on landing, split on impact, and never vanish; keep powder massless

**What it is.** Sumner et al. generate particles from the volume attached to the moving object, with particle count `n = Δv/φ` for particle volume `φ`, initial velocity from the object velocity plus random perturbation, and add each particle's volume back to the column it hits [F19]. The open-source Loam project represents thrown ground partly as **lumps of 3–10 grains' worth**, splitting a lump in two at its breaking speed and into single grains at twice that speed; the pieces share the lump's ground exactly [F21]. Modern game snow talks (Batman, TLOU2) are mainly rendering/particle-screen-space work, not mass-conserving soil mechanics [F22][F24].

**Recipe** (numbers for the existing 700-clump cap in §2.6):
- Mass units: use 2D area in px². Pile column of height `h_i` at width `4 px` holds `4*h_i px²`. A clump of equivalent area `A` has radius `r = sqrt(A/π)`.
- Size classes (by count, not by area): 70% crumbs `r ≈ 1–2 px` (`A ≈ 3–13 px²`), 25% clumps `r ≈ 2–4 px` (`A ≈ 13–50 px²`), 5% chunks `r ≈ 4–6 px` (`A ≈ 50–113 px²`). Pick `n` so `ΣA = V_throw`; if `n > 700`, **merge** the smallest clumps (sum areas, mass-weighted position) rather than dropping any. For a 10-column-wide, 40 px-deep, 4 px pitch cut, `V_cut = 1600 px²`; at mean area 25 px² that is 64 clumps.
- Launch: `v_launch = 0.9*v_pointer + (0, -u_up) + radial*noise`, with `u_up ≈ 60–160 px/s` (scaled by cut rate), radial noise ±30–60 px/s, and `v_pointer` capped at ~1200 px/s. Gravity `g ≈ 800–1000 px/s²` (screen-scale, visually plausible). Sumner uses the object's point velocity plus random perturbation and a creation probability increasing with acceleration [F19]; the pointer analogue is `v_launch` scaled by pointer speed, with throw fraction from finding 4.
- In flight: integrate `v += g*dt`, `p += v*dt` at the fixed timestep; collision test with the row's heightfield at `x = p.x`; sub-step if `|v|*dt > 2 px` to avoid tunnelling through tall piles.
- Breakup: on impact with speed `> v_break` (e.g., 350 px/s), split into 2 pieces (same total area); above `2*v_break`, split into single grains. Splitting only changes `n`; renormalize positions so area sums exactly. In flight, no breakup needed; let collision do it.
- Landing/re-deposition: add `A/dx = A/4` px of height to the hit column, spread with a normalized 3-tap kernel `[0.25, 0.5, 0.25]` so it doesn't form a spike; if the clump hits a window edge/corner, use the nearest row. If it leaves the screen, either add its area to the edge column or track it in an explicit `escaped_mass` counter — do **not** silently delete it.
- Powder puffs: massless sprites only (or ≤5% of `V_throw` from tiny `r < 1 px` grains). Spawn 1–3 sprites per hard landing/clump split, radius 4–10 px, alpha fade 0.2–0.5 s, no collisions. This keeps the 700-clump budget for mass-carrying chunks.
- Invariant to assert in debug: `Σ(h_i*4) + Σ(π r_j²) = const` (plus explicit `escaped_mass` / compaction), every fixed step. For in-flight clump mass, store `A` directly rather than recomputing from a rounded radius.

**Expected effect.** Thrown snow looks like crumbly clumps that arc, break, and add back to the pile instead of vanishing; mass bookkeeping becomes checkable. **Effort.** Low–medium. **Risks.** Clump-clump collisions and clump landing kernels can create spikes; avoid full rigid-body/PBD for this.

**PBD / falling-sand / MPM verdict.** See §2.6 and §3: PBD [F28] is unnecessary for ballistic clumps (and has no advantage over position + heightfield collision unless clumps must stack/roll on each other); a Noita-style pixel automaton [F25] is the wrong data structure for a 1D pile; 2D/3D MPM [F26][F27] is overkill by orders of magnitude.

**Sources:** [F19], [F21], [F28], [F25], [F26], [F27].

---

### 6. Hysteresis: keep a stop slope and a higher start slope (about 6–10° apart for snow), and seed the rolling layer when the start slope is crossed

**What it is.** Granular piles are not at the angle of repose after an avalanche; they are stable at a lower angle and need an extra tilt/perturbation to start moving again. Lee & Herrmann's molecular-dynamics piles showed a finite tilting angle `θ_T` (they describe it as typically a few degrees) between the repose slope and the maximum stable/marginal slope [F16]. For snow, the angle of repose itself depends on grain shape and sintering/cohesion: Willibald et al. measured about 20° for glass beads and 21.5° for ice beads at −40 °C, with snow types higher and an additional cohesion contribution from sintering of 1.5–9.4° as temperature rises from −40 to −2 °C (empirical Arrhenius term; fitted activation energy 1.2 eV) [F13]. Dry-slab avalanches release mainly on 30–45° slopes, most between 35 and 40° [F17].

**Recipe.**
- `alpha = tan(theta_stop)` for the HK exchange (deposition/erosion zero at stop slope).
- `alpha_start = tan(theta_start)`, with `theta_start - theta_stop ≈ 5–10°` for decorative snow. Starting point: `theta_stop ≈ 31–33°` (`alpha ≈ 0.60–0.65`), `theta_start ≈ 38–40°` (`alpha_start ≈ 0.78–0.84`). This is close to the current `s=0.7` (35°) as a midpoint and gives a visible hold-then-release.
- In the two-layer solver, only when a cell's `|slope| > alpha_start` and `m_i` is small, move a tiny seed from static to rolling: `seed = min(0.01*u_i, seed_rate*dt)` (e.g., 1% of the local column once per oversteep event). Then the normal exchange (`E<0` above `alpha`) amplifies `m`, producing a finite avalanche; when the slope falls below `alpha`, `E>0` deposits `m` and the flow stops. Cells below `alpha_start` never spontaneously generate `m` (metastability).
- If using the ADMM projection instead of a rolling layer, hysteresis is simply: do not project until `max slope > alpha_start`; then project all the way to `alpha_stop`. This yields stick–slip reloading cycles. For an even more intermittent look, add a small probability per second of seeding cells within ~10% of `alpha_start` (landing flakes already provide this).
- For dry sand/petals, shrink the gap to 2–4°; for wet/refrozen snow, widen it to 10–15° (but cap the vertical wall look).

**What it buys visually.** You stop seeing a pile "sag" continuously at exactly the repose slope. Instead the pile builds a slightly proud shoulder, holds it, then a finite chunk starts rolling and stops on the lower cone. That is the classic intermittent avalanche / stick-slip look, and it costs one threshold + one tiny seed per column. **Risks.** Too much hysteresis makes cliffs that look like styrofoam; too little looks like slow syrup. Intermittency also depends on catch-up: if the fixed step runs many sweeps it will look continuous, so use the rolling layer for the front.

**Sources:** [F16], [F13], [F17]; implementation is a direct adaptation of the HK exchange (§2.2).

---

### 7. Cohesion and fracture: hold vertical snow walls up to `H_c = 4c/(rho*g) * tan(45° + phi/2)`, then release the top as slabs/chunks

**What it is.** A vertical cut in a cohesive Mohr–Coulomb material does not fail by local pair toppling; a wedge slides along a plane from the toe of the cut. The Culmann/Rankine vertical-cut result is `H_c = 4c/(rho*g) * tan(45° + phi/2)`, where `c` is cohesion (Pa), `rho` density (kg/m³), `g` gravity, `phi` internal friction angle. I derived it from a planar wedge (below); the same `tan(pi/4 + phi/2)` factor appears in Salençon's yield-design analysis of the vertical cut [F18]. This is an **own derivation** checked against that factor, not a quotation of a textbook page.

**Recipe and numbers** (derivation in §2.4):
- In physical units, `H_c = (4 c / (rho g)) * tan(pi/4 + phi/2)`. For `phi = 30°`, factor = 1.732; for `phi = 35°`, factor = 1.921.
- Illustrative values (own arithmetic from the formula; use as tuning targets, not measured snow shear strengths):
  - `c = 0.2 kPa, rho = 200, phi = 30°` → `H_c ≈ 0.71 m`
  - `c = 0.5 kPa, rho = 200, phi = 30°` → `H_c ≈ 1.77 m`
  - `c = 1.0 kPa, rho = 200, phi = 30°` → `H_c ≈ 3.53 m`
  - `c = 2.0 kPa, rho = 300, phi = 35°` → `H_c ≈ 5.2 m`
- Snow context: measured densities in the angle-of-repose experiments were 267–559 kg/m³ for ice-bead/natural snow types [F13]; a RAMMS LiDAR-initialisation study held snow density at 300 kg/m³ in its simulations [F32]. Sommerfeld's centrifugal tensile tests give a *maximum strength envelope* `log10 σ_m = -4.3 + 3 log10 ρ` with `σ_m` in units of 10² N/m² and ρ in kg/m³ [F15]; that is an upper envelope (e.g. ~5 kPa at 100 kg/m³, ~40 kPa at 200 kg/m³, ~135 kPa at 300 kg/m³), not a typical shear cohesion — use `c ≈ 0.2–2 kPa` as a visually held vertical-wall range and expose `H_c` directly in pixels.
- Pixel conversion: `H_c_px = H_c_m * px_per_m`. At 100 px/m, the 0.2–1 kPa examples are 71–353 px, i.e. fresh snow walls can hold tens to a few hundred pixels. At 300 px/m the same physical wall is three times taller in px; angle hysteresis is scale-free, cohesion is not.
- Undercutting/overhang chunk: for a cohesive slab of thickness `h` projecting horizontally by `L`, treat it as a cantilever: max tensile stress at the root is `3 rho g L² / h` (uniform load, rectangular section), so break when `L > L_c = sqrt(σ_t h / (3 rho g))` (*own derivation*). With `σ_t = 1 kPa, rho = 200, h = 1 m`, `L_c ≈ 0.41 m`; with `σ_t = 5 kPa`, `L_c ≈ 0.92 m`.
- Implementation in a 1D height field: after the pointer cuts, compute wall height at the two new edges. If the wall height `H ≤ H_c`, **suspend the repose limiter for that wall** (let it stand vertically). If `H > H_c`, remove the excess top `H - H_c` (plus a chosen slab thickness) as one or more clumps across a small contiguous width (e.g. 4–12 columns), giving them the pointer's lateral velocity; then resume normal slumping. A cornice/overhang cannot truly exist in a pure 1D height field (one height per column); either add a `slab_mask`/second layer of supported snow, or accept that a cornice is approximated by a cohesive wall that collapses once `H > H_c` or once its unsupported span exceeds `L_c`.

**Expected effect.** A hand/shovel cut can leave a crisp vertical snow wall that stands for a while, then breaks off in chunks instead of immediately slumping like dry sand. This is the single biggest "snow vs sand" cue after the rolling layer. **Effort.** Medium; **risks.** Need to keep mass accounted for when slabs become clumps; overly large `H_c` leads to floating walls next to trenches; a 1D field cannot represent caves or real overhangs.

**Sources:** [F18], [F13], [F15]; formula derivation and arithmetic are own work.

---

### 8. Time stepping: fixed 120 Hz simulation + accumulator + render interpolation; make every pile operation fixed-step and clamp frame time

**What it is.** Gaffer's “Fix Your Timestep!” article [F29] describes the standard fix: accumulate real frame time, consume it in fixed-size simulation steps, and interpolate between previous and current state by `alpha = accumulator / dt`. It also warns about the spiral of death and shows clamping `frameTime` to 0.25 s. This is exactly what makes the same pile evolve identically at 30, 60 and 144 fps.

**Recipe.**
- Sim step `h = 1/120 s` if running the rolling layer (needed for CFL at `beta ≈ 100–150 col/s`); `h = 1/60 s` is enough if only using ADMM/toppling on a 30 Hz target.
- Each render frame: `acc += min(frame_dt, 0.25)`; run `n = min(floor(acc/h), 5)` fixed steps, subtracting `h` each time; if `n` hits the cap, drop the remaining excess (`acc = fmod(acc,h)` or set `acc=0`) so time never spirals. `alpha = acc/h`.
- Render height `h_render[i] = prev[i]*(1-alpha) + cur[i]*alpha`; store previous heights only for dirty rows (480–960 floats per row is trivial). At 60 fps this gives 2 steps at 30 fps, 1 step at 60 fps, and a step every 2–3 frames at 144 fps, with interpolation removing visual stutter. At 30 fps, if the fixed step is 1/120, you take 4 steps per frame — each step cheap O(n), still fine.
- Do **not** multiply limiter transfers by `dt`; if a rate is physical (melt, deposition, seeding), use `1 - exp(-dt/tau)` or `rate*dt` inside the fixed step. The existing `min(10*dt, 0.5)` scaling is the direct cause of the frame-rate dependence and the slow cliff relaxation.
- Apply pointer input at fixed steps too: record pointer position at the start and end of the render frame, linearly interpolate along that segment for each fixed step, and compute pointer velocity from the segment; otherwise a fast flick at 30 fps removes a different volume than the same flick at 144 fps. Cap the per-step pointer segment length to avoid teleporting through a pile in one step.
- If only the pile is stepped at 30 Hz while flakes run every frame, queue flake landings with their event time and apply them at the matching step; otherwise landing positions and mass depend on fps.

**Expected effect.** Same avalanche at 30, 60, 144 fps (up to interpolation smoothing); no spiral of death on a laptop under load; deterministic tests with fixed input script. **Effort.** Low. **Risks.** Extra one-step latency (≤8–16 ms); if you drop time at the cap, simulation intentionally slows under extreme load rather than exploding.

**Sources:** [F29].

---

### 9. Do not use 2D MPM, a per-pixel falling-sand automaton, or PBD for the pile/clump simulation — use them only as visual reference

**What it is / numbers.** Stomakhin et al.'s snow MPM [F26] is a 3D hybrid Eulerian/Lagrangian continuum simulation with an elasto-plastic constitutive model, semi-implicit integration (`dt ≈ 0.5e-3`, explicit would need `~1e-5`), 4–10 particles per grid cell, 10–30 conjugate-residual iterations, and examples using `3×10^5` to `7.5×10^6` particles; reported costs are **2.1–35.7 minutes per frame** on an 8-core Xeon X5550 (the digging example: `7.5×10^5` particles, grid `700×120×210`, 3.8 min/frame). The 2D MLS-MPM “88 lines” demo [F27] is much smaller — an 80×80 grid, 1,500 particles, `dt=1e-4`, `frame_dt=1e-3` (10 substeps per drawn frame), MIT-licensed — but it still computes a continuum deformation gradient + SVD/plasticity per particle and 9-node P2G/G2P transfers per substep. For a decorative 1D overlay with 700 clumps, that is two orders of magnitude too much machinery and has no natural coupling to the column-height renderer. PBD [F28] is a position-projection method whose stability is independent of timestep but which still needs solver iterations for stacking/contact; for ballistic clumps a simple position/velocity + heightfield collision is cheaper and perfectly adequate. Noita's GDC talk [F25] explains its falling-sand engine: 64×64 chunks, dirty rectangles, four checkerboard update rounds to avoid same-buffer races, each updated pixel can move up to 32 px; that is excellent for a 2D pixel world but the wrong representation for 4 px-wide columns and per-column gradients. (For completeness, a 1080p pixel grid is ~2.07 M cells; even the active 28×28 area around the pointer is only 784 cells, so a local automaton would be cheap, but it still would not give you the 1D height interface without a second representation.)

**Verdict.** Skip for this program. Use clumps + heightfield + two-layer rolling layer. Revisit PBD only if you later want clumps to pile into a separately rendered granular mound.

**Sources:** [F26], [F27], [F28], [F25].

---

## 2. Details

### 2.1 Slope limiting in 1D: what conserves mass, exact envelope pseudo-code, and projection test

**The continuous sandpile model.** Prigozhin's variational sandpile model is
`h_t + ∇·q = w`, `q = -m ∇h`, `m ≥ 0`, `|∇h| ≤ k`, `m(|∇h| - k) = 0`,
with `k = tan(alpha_r)`; the admissible set is `K = { phi : |∇phi| ≤ k }` (with boundary conditions), and the evolution is the variational inequality `(h_t - w, phi - h) ≥ 0` for all `phi ∈ K` [F3]. With no source and no-flux boundaries, the long-time limit of the gradient flow is the least-squares projection of the initial profile onto `K ∩ {mean = initial mean}`. Barrett & Prigozhin derive a dual formulation in terms of the flux `q` (`φ(q)=k∫|q|`, smoothed by `|q|_ε = sqrt(|q|²+ε²)` then Raviart–Thomas + SOR) [F4]; Dumont & Igbida relate the implicit-Euler dual to Monge–Kantorovich transport [F5]. These are the right mathematical references for "mass-conserving sandpile projection", but they do not give a one-pass 1D algorithm for the nonnegative, mass-constrained case.

**O(n) cone envelope (distance transform).** For `s` the maximum height difference per column:
```
# Greatest s-Lipschitz minorant: g_i = min_j (h_j + s*|i-j|), g <= h
g = copy(h)
for i = 1 .. n-1:   g[i] = min(g[i], g[i-1] + s)
for i = n-2 .. 0:   g[i] = min(g[i], g[i+1] + s)

# Least s-Lipschitz majorant: G_i = max_j (h_j - s*|i-j|), G >= h
G = copy(h)
for i = 1 .. n-1:   G[i] = max(G[i], G[i-1] - s)
for i = n-2 .. 0:   G[i] = max(G[i], G[i+1] - s)
```
This is the L1/infimal-convolution special case of the distance-transform/min-convolution family for which Felzenszwalb & Huttenlocher give linear-time lower-envelope algorithms [F1]. `sum(g) ≤ sum(h) ≤ sum(G)`, with strict inequality whenever any slope is clipped. They are not avalanche solvers: `g` throws away the clipped peaks, `G` invents mass in valleys. The important negative result is that the famous O(n) distance-transform machinery solves an **envelope** problem, not the **mass-conserving projection** problem.

**Pair-toppling projection (fast, local, mass exact).** For each edge with excess, move half the excess from the high column to the low column. In 1D this is the simplest mass-conserving limiter. It is stable, nonnegative if started nonnegative, and its fixed point is slope-limited, but sequential order biases the result (tests above). It is also the Gauss–Seidel relaxation of the constrained least-squares problem; each pair update is a projection onto one two-cell constraint. It converges slowly for very tall cliffs (`≈ O(H/s)` sweeps; 206 for H=300 px, s=0.7, n=480; 1,416 for my random 100 px test). Running fixed sweeps per fixed step makes the visual speed controlled and resolution-independent. The published "projected-diffusion" scheme of Finzi Vita is a related local-projection finite-difference method with a control variable that routes source sand along critical slopes; its own table shows the problem: with a full-support source, iterations grow like N (N=11: 11, N=51: 51, N=101: 101), but with reduced support they grow like N² (N=11: 21, N=51: 421, N=101: 1641; one CPU time example 3.78 s on 2005 hardware) [F2]. So local projection alone is not a height-independent solver.

**ADMM projection for the exact target.** The problem is
`min_g 1/2 ||g-h||²` subject to `g ≥ 0`, `Dg ∈ [-s, s]`, `1ᵀg = Σh`, with `D` the forward-difference matrix. The KKT system is what the current limiter is slowly relaxing; ADMM solves it with two constraint sets.

Pseudo-code (derived and tested here):
```
project_repose(h, s, M=sum(h)):
  n = len(h)
  rho1 = 2.0; rho2 = 8.0
  # A = (1+rho1) I + rho2 D^T D; tridiagonal:
  # diag[0]=diag[n-1]=1+rho1+rho2; diag[i]=1+rho1+2*rho2
  # sub/super diagonal = -rho2
  u = zeros(n); v = zeros(n-1)
  g = h; g_prev = h
  z = max(h, 0)
  w = clamp(D @ h, -s, s)
  target = M
  for it in 0 .. max_iter:              # max_iter = 80..150; stop on tolerance
      g_prev = g
      rhs = h + rho1*(z - u) + rho2 * D^T (w - v)
      # D^T q = (-q[0], q[0]-q[1], ..., q[n-2])
      x = thomas_solve(A, rhs)
      y = thomas_solve(A, ones(n))       # constant; cache between calls
      lam = (sum(x) - target) / sum(y)
      g = x - lam * y                    # exact mass, O(n)
      z_new = max(0.0, g + u)
      u += g - z_new; z = z_new
      Dw = D @ g
      w_new = clamp(Dw + v, -s, s)
      v += Dw - w_new; w = w_new
      if max(|Dw|) <= s + 1e-4 and max(|g - g_prev|) < 1e-4:
          break
  return g
```
`A` is SPD; its factorization/Thomas coefficients depend only on `n`, `rho1`, `rho2` and can be cached once per row width (and even `y` is constant). The only per-iteration work is two O(n) tridiagonal solves plus vector operations. Because `g` is projected with the mean exactly each iteration, `Σg = M` always; `z` enforces `g≥0`; `w` enforces slope. One caveat: `g` itself approaches feasibility as the dual variables converge; stop on tolerance and/or finish with two pair-toppling sweeps to guarantee hard `|Dg| ≤ s`. My Python prototype on n=480, s=0.7:
- 300 px spike + 110-column blob: stable at `max slope = 0.700`, same mass, nonnegative by 100–150 iterations with `rho1=2, rho2=8`;
- 300 px spike alone: stable by ~150; random rough profile still had `max slope = 0.7178` at 150, so use tolerance stopping (or 200–300 iterations) for arbitrary profiles;
- 15 random n=8 profiles matched a reference Dykstra projection to ≤4.5e-5 after 200 iterations.
This is O(n·K) with K≈50–200, independent of pile height. I did not find this particular ADMM algorithm in the literature I read; it is a direct application of ADMM to the Prigozhin projection, so treat the implementation as own work and validate on target.

**Controlled-speed animation from an exact target.** Once you have `g` with the same mass as `h`, use
`h ← h + (1 - exp(-dt/tau))*(g - h)` at each fixed step (tau ≈ 0.2 s).
This is an exact exponential for fixed `g`, frame-rate independent when `dt` is fixed, preserves mass (`Σ(g-h)=0`), preserves nonnegativity (convex combination), and reaches `g` in ~3τ. If you recompute `g` only after additions/cuts, it looks like a smooth global slump; combine it with the HK rolling layer for a moving front and you get both exact long-time repose and local motion. Do **not** use this blend as the only avalanche model if you want the front to travel visibly.

**Mass conservation cheat-sheet.**

| Method | Per-iteration cost | Mass exact? | Nonnegative? | Notes |
|---|---|---|---|---|
| FH cone minorant/majorant | O(n) total | No (loses/creates mass) | Yes for nonnegative h | Envelope only, not avalanche |
| Pair toppling sweeps | O(n) per sweep | Yes | Yes | Order-biased; ~O(H/s) sweeps to relax a cliff |
| Projected diffusion (Finzi Vita) [F2] | O(n) per step | Not guaranteed by plain nodal projection; [F2] routes the source with a control variable, audit before relying on it | Yes | N–N² iterations worst case |
| ADMM L2 projection (own) | O(n) per iteration, K=50–200 | Yes (mean enforced each g-step) | Yes (z-projection) | Exact static target; blend for motion |
| HK two-layer upwind | O(n) per step | Yes in flux form (closed boundaries) | Yes if clamp | Visible moving layer; CFL-limited |

**GPU thermal/talus erosion.** Jákó & Tóth's GPU thermal-erosion model [F33] is a useful cross-check and a warning. For each cell with height `b` and eight neighbours `b_i`, it takes `H = max_i(b - b_i)` and moves at most `ΔS = a*H/2` per iteration (`a` = cell area; the paper says `/2` is the maximum, otherwise the algorithm oscillates), scaled by `Δt*K_t*R_t(x,y)` for local hardness `R_t`. Material is moved only to lower neighbours within the talus angle (modulated by hardness), distributed in proportion to their height differences, through virtual outflow "pipes" so that no cell is written twice in parallel. It is still an iterative local relaxation — not a single-shot solver — and its parallel form is essentially the 2D analogue of the half-excess toppling rule above. Reported GPU speeds: at 1024×1024, 15.47 ms/iteration on the fast GPU versus 1647 ms/iteration on CPU; 512×512 3.835 ms GPU; 128×128 0.295 ms GPU (CPU configuration 1 was 82.8, 325, 1289.1, 5165.6 ms/iteration for 128²–1024²) [F33]. So a GPU makes each sweep cheap but does not reduce the number of sweeps needed for a tall cliff; the same caveat as local projection applies.

### 2.2 Two-layer avalanche models: BCRE, Hadeler–Kuttler, Savage–Hutter

**BCRE (Bouchaud, Cates, Ravi Prakash, Edwards 1994).** Variables: static height `h` and rolling-layer thickness `R` (height the rolling grains would occupy if immobilized). The simplified 1D form (from [F7], eq. 1) is
`∂_t h = -E(x,t)`, `∂_t R = v_d ∂_x R + E(x,t)` (their sign convention for downslope x), with exchange
`E = γ R (θ - θ_n)` for thin rolling layers, where `θ ≈ ∂_x h` and `θ_n` is a neutral angle near 30° for dry sand; `γ` is a collision frequency (on the order of 100 Hz in the scaled model of Emig et al. [F10]).
For thick layers, Boutreux et al. replace the `R`-proportional exchange by a saturated form `E = v_up (θ - θ_n)` for `R > λ`, with `v_up = γ λ` [F7]. Original BCRE also includes a diffusion term `D ∂_xx R` and a curvature term in the exchange. In flux form (with the sign of the rolling velocity chosen for the x direction), `∂_t R + ∂_x(v_d R) = E`; then `∂_t h + ∂_t R = -∂_x(v_d R)`, so total `h+R` is conserved with zero flux at boundaries. Emig et al. show exact nonlinear solutions with shocks: the characteristic shock forms at `t_s = -1/(γ R'_{0,max})` [F10]. Alamino & Prado point out that original BCRE with a non-constant velocity and without a conservative discretisation can fail mass conservation, and propose a corrected set with `∂_t S = γ [Rξ'/(R+ξ')] [ρ_s tanθ_r - ∂_x S] + κ∂_xx S` etc. [F9]. **Practical verdict:** BCRE is the historical parent and gives the right intuition, but constant drift velocity `v_d` makes rolling grains keep moving on flat surfaces and its linear exchange produces shocks; use HK with slope-dependent velocity and upwind flux unless you specifically want BCRE's wave solutions.

**Hadeler–Kuttler (HK) two-layer model.** In the notation of Finzi Vita's papers [F6][F2]:
```
∂_t v = beta * ∇·(v ∇u) - gamma * (alpha - |∇u|) * v + f
∂_t u = gamma * (alpha - |∇u|) * v
```
where `u` is the standing/static pile height and `v` is the rolling-layer thickness (same length units), `alpha` is the maximal slope (tan of repose angle), `beta` is mobility (grain velocity = `beta |∇u|`, units L/T), `gamma` is collision/exchange rate (1/T), and `f` is a source (snowfall). The exchange term appears with opposite signs in the two equations, so `u+v` is conserved when `f=0` and the boundary flux vanishes; the boundary condition `v ∂_n u = 0` is consistent with total mass conservation, and for closed domain `∂_n u = 0` [F6]. The steady/similarity theory in [F6] gives explicit 1D profiles for constant source, and Finzi Vita shows the evolving profiles converge to them.

**Stable explicit 1D scheme (finite-volume upwind; adapted from [F2], eqs. 3.12–3.14 and [F6], eq. 15).**
```
# arrays u[0..n-1], m[0..n-1]; dx = 1 column; closed ends: F[-1/2]=F[n-1/2]=0
# 1) face velocities and upwind rolling flux
for k = 0 .. n-2:
    du = u[k+1] - u[k]                  # px per column
    v_face = -beta * clamp(du, -du_max, du_max)   # columns/s; negative = leftward
    F[k] = v_face > 0 ? v_face * m[k] : v_face * m[k+1]
F[-1] = 0; F[n-1] = 0
# 2) exchange and update
for i = 0 .. n-1:
    dU = 0.5*(u[min(i+1,n-1)] - u[max(i-1,0)])    # central slope; or use maxmod of one-sided slopes
    s_i = abs(dU)
    E = gamma * (alpha - s_i) * m[i]   # E<0: static -> rolling; E>0: rolling -> static
    # hysteresis seeding BEFORE exchange:
    if s_i > alpha_start and m[i] < seed_cap:
        seed = min(u[i], seed_rate * dt)
        u[i] -= seed; m[i] += seed
    divF = (F[i] - F[i-1]) / dx        # F[i] is flux on right face of cell i
    m_new[i] = max(0.0, m[i] + dt * (-divF - E))
    u_new[i] = max(0.0, u[i] + dt * E)
u = u_new; m = m_new
```
Implementation notes:
- Use the same slope sign convention consistently. With `v_face = -beta*du` in my index convention, a pile sloping down to the right (`u[k+1] > u[k]`, `du>0`) has `v_face<0`, i.e. flow from `k+1` to `k` (leftward/downhill); the upwind flux correctly uses `m[k+1]`. If your coordinate x increases downslope, flip the sign.
- Resolution scaling: angles are dimensionless, but `beta` has units of columns/s. If column width is fixed at 4 logical px and logical-sizes scale with the render scale, `beta` in columns/s is already scale-free. If you want the front to cross a fixed *fraction of the screen* per second on both 1080p (480 columns) and 4K (960 logical columns), set `beta = k * n_columns / alpha_start` (e.g. k=0.15 row/s gives `beta≈75–90 col/s` at n=480); alternatively define `beta = v_px_per_s / (dx_px * alpha_start)` and convert. `H_c` in px scales with `px_per_m`, so convert cohesion/physical heights explicitly rather than assuming all px values scale alike.
- Using central slope in the exchange makes local peaks/valleys zero slope, which is fine; Finzi Vita's scheme uses a maxmod derivative for `|∇u|` and an upwind derivative in the direction of maximal ascent for the flux [F2], which gives better results near kinks. For a 4 px column overlay, central slope plus capped du is simpler and adequate.
- The upwind flux is monotone and mass conserving. It adds numerical diffusion proportional to `|v|*dx/2`; if fronts look too smeared, reduce `dx` or use a second-order TVD/MUSCL reconstruction (but that is more code).
- Stability: face CFL `max|v_face| * dt / dx ≤ 0.5–0.8`. With `beta=100 col/s`, `alpha=0.65`, `dt=1/120`, `dx=1`: `v*dt/dx = 100*0.65/120 = 0.54` (inside 0.5–0.8); clamp `du` to `du_max ≈ 1.2–1.5` so a cut cliff's face velocity stays bounded. Exchange rate: `dt*gamma*max(|alpha - s_i|) < 1`; with `gamma=20`, `dt=1/120`, a cliff with `s_i=1.5` gives `20*0.85/120=0.14` (safe); if `gamma=50` still 0.35. Source `f` adds `dt*f_i` to `m_i` (fresh snowfall lands as rolling mass first; that is natural). If you add explicit diffusion `D`, require `dt ≤ dx²/(2D)` in 1D.
- Published stable choice: Finzi Vita integrated the HK system explicitly with `dt=0.005`, `dx=0.01` (CFL=0.5), `beta=gamma=alpha=1` in scaled units [F2]. The scheme converged to the correct steady state in their tests.
- Rolling layer rendering: draw `u_i` as the pile and optionally add a moving cap of thickness `m_i` (or tint the top `m_i` of the column), or spawn small clump particles from cells where `|v_face|*m_i` is high. The cap makes the moving layer visible; keep `m_i` in the mass budget (total snow at a column is `u_i + m_i` for rendering if you don't want a jump when `m` is present).

**Savage–Hutter (SH) depth-averaged equations.** For completeness, the 2D SH system in curvilinear terrain coordinates is [F11]:
```
∂_t h + ∂_x(h u) + ∂_y(h v) = 0
∂_t(hu) + ∂_x(hu² + ½ β_x h²) + ∂_y(huv) = h s_x
∂_t(hv) + ∂_x(huv) + ∂_y(hv² + ½ β_y h²) = h s_y
```
with `β_x = ε cosζ K_x`, `β_y = ε cosζ K_y`, earth-pressure coefficients from Mohr–Coulomb:
`K_x^{act/pass} = 2 [1 ∓ sqrt(1 - cos²φ / cos²δ)] / cos²φ - 1` (in the form given in [F11]) and `K_y` a related expression, with `φ` internal friction, `δ` bed friction, `ε` aspect ratio. The source includes gravity along the slope minus Coulomb basal friction and curvature terms. The eigenvalues are `u_n ± sqrt(h(β_x n_x² + β_y n_y²))` and `u_n` [F11], so finite-volume Godunov/HLL/MUSCL schemes apply. For snow, the Voellmy bed friction `τ = μσ + ρ g v² / ξ` is the usual rheology; MinVoellmy v1 implements a modified version with an explicit upstream scheme, `CFL C = |v_x|dt/dx + |v_y|dt/dy < 1` (they recommend `cfl ≈ 0.5`), and an implicit friction step for the velocity-squared term to avoid a time-step restriction [F12]. **Verdict for this program:** SH is 2D, needs depth-averaged velocity/momentum fields, Riemann fluxes, and friction laws; far more than needed for a 1D side-view pile. HK already provides a visible moving layer and mass conservation. SH would only be worth it if you wanted realistic runout distances on terrain with variable friction. (Also note the SH system is not rotationally invariant unless `β_x=β_y`, and loses hyperbolicity at velocity-gradient zeros [F11].)

### 2.3 Hysteresis: exact numbers and implementation notes

- **Granular experiments/MD.** Lee & Herrmann define `θ_R` (angle of repose after avalanches), `θ_MS` (angle of marginal stability, maximum stable pile), and `θ_T` (tilting angle needed to make a repose pile fail); they measure a finite `θ_T`, described as typically a few degrees, so `θ_R < θ_MS` [F16]. Their simple theory gives `θ_MS = arctan(3µ)` for their 2D model, but that is specific to their stress approximation, not a universal snow number.
- **Snow angle of repose.** Willibald et al. [F13] fit `α(c,T) = α_gb + A(1/c - 1) + B exp(-C/(k_B T))`, with `α_gb ≈ 20°` (glass beads), `A = 13.3°`, `B = 1.5×10²³` (the exponential term is in degrees), `C = 1.2 eV`; measured snow-type `Δα_c` from −40 to −2 °C is 1.5–9.4°, depending on snow type/grain size. At `c=0.71` (rounded grains) the low-temperature shape contribution is +5.4°, giving ~25.4° at −40 °C and ~33.8° at −2 °C; faceted grains `c≈0.56` give ~30.5° low-T and ~38.8° warm; `c≈0.5` gives ~33.3° and ~41.6°. This is the best quantitative basis I found for snow repose being ~25–42° and temperature/cohesion dependent. Abe measured 45 ± 2° for graupel layers near 0 °C [F14] — a reminder that wet/rounded granular snow can be steeper.
- **Slab release angles.** Dry-slab avalanches are mostly triggered on 30–45° slopes, most between 35 and 40°; the paper notes the effective friction angle is around 30° and that slope angle matters less than snowpack properties [F17]. This is a *release* threshold for slab avalanches, not the angle of repose of a loose pile; use it only as intuition for `alpha_start` if you want slab-like snow.
- **Recommended model gap.** Stop slope `θ_stop ≈ 31–33°` (`s_stop ≈ 0.60–0.65`), start slope `θ_start ≈ 38–40°` (`s_start ≈ 0.78–0.84`). The angle gap is 6–9°, larger than dry-sand tilting hysteresis (a few degrees) because snow is sintered/cohesive. For a "cold" pile, reduce cohesion and use a smaller gap (3–5°); for a "warm/wet" pile, increase `θ_stop` toward 35–38° and gap toward 10–12°.
- **Visual result.** Without hysteresis, if the rolling layer is present, it can creep continuously at any slope near `alpha`, producing a slow sag. With a higher `alpha_start` and seed-only-when-crossed logic, the same pile holds a slightly over-steep shoulder, then launches a visible wave that stops at `alpha`; this is the intermittent/stick-slip behavior seen in real piles and in the hysteresis literature [F16]. Landing flakes and pointer cuts provide natural perturbations; if you want more frequent events, add a tiny noise term to `alpha_start` per column or a low probability per second.

### 2.4 Cohesion and fracture: derivation, values, and a cheap 1D criterion

**Culmann vertical-cut derivation (own derivation).** Consider a vertical cut of height `H` in a soil with unit weight `γ = ρg`, cohesion `c`, friction angle `φ`, no surcharge, and a planar failure wedge bounded by the vertical cut and a plane rising at angle `α` from the toe to the horizontal ground behind the cut. The wedge area is `½ H² cotα`, weight `W = ½ γ H² cotα`; the failure plane length is `L = H/sinα`. Resolving forces along and normal to the plane (no horizontal external force):
`N = T cotα`, `T = cL + N tanφ`, and `W = T/sinα`.
Eliminating `N,T` gives equilibrium for `H ≤ H_c(α) = 2c cosφ / [γ cosα sin(α-φ)]`. Maximising the denominator (i.e. minimising `H_c`) gives `α = 45° + φ/2`, and
`H_c = 4c / (γ) * tan(45° + φ/2) = 4c/(ρ g) * tan(pi/4 + φ/2)`.
For `φ=0` this reduces to the familiar `4c/γ`. The factor `tan(pi/4+φ/2)` is the same factor that appears in Salençon's yield-design vertical-cut analysis [F18]; I did not find the exact displayed formula in an open textbook during this search, so the derivation above is included explicitly.

**Variants and cheap failure criteria.**
- **Vertical snow wall after a cut.** Let `H_wall` be the height difference between the cut column and its neighbour. If `H_wall ≤ H_c`, allow the wall to stand (skip the repose limiter across that edge); if `H_wall > H_c`, remove the top `H_wall - H_c` (or a slab thickness of 2–4 columns) and convert it to clumps/rolling mass. This is an O(1) check at the two edges of the pointer cut, plus the slab's width.
- **Undercutting.** In 1D, an undercut is a tall column adjacent to a deep cut; the wall-height test covers it. If you add a `supported` mask (a second bit per column: snow that is part of a cohesive slab vs loose snow), an undercut slab fails when its unsupported horizontal span exceeds the cantilever `L_c = sqrt(σ_t h / (3 ρ g))` (own derivation: uniform load `w=ρgh`, root moment `M=wL²/2`, section modulus `h²/6`, root tensile stress `M/S = 3ρgL²/h` set equal to σ_t). With `σ_t` 1–5 kPa, `h=1 m`, `ρ=200 kg/m³`, `L_c ≈ 0.41–0.92 m`.
- **Cornices.** A true cornice is a 2D overhang; in 1D there is no horizontal overhang geometry. Approximate it with a cohesive wall: a cornice collapses when its protruding span exceeds `L_c` or its height exceeds `H_c`. If cornices matter visually, add a thin `slab` layer above the heightfield (thickness per column) and test its unsupported length.
- **Snow vs soil numbers.** Use `H_c` in metres and convert with a chosen `px_per_m`; because `H_c ∝ 1/ρ` and `∝ c`, warm/dense slabs need much more height to fail. For a decorative overlay, choose `H_c` directly in pixels (e.g. 40–160 px depending on desired "packed snow" look) and derive `theta_stop/theta_start` from §2.3. The formula gives the scaling to change with density/moisture (e.g. melting reduces `c` sharply, so walls collapse as snow melts).
- **What real snow does that this misses.** Dry-slab release is normally a weak-layer fracture/crack-propagation problem (anticrack/shear fracture), not a Culmann slope failure; if you want slabs to whumpf and propagate, a simple 1D local criterion will not reproduce that. For a decorative overlay, the Culmann wall + cantilever chunk rule is the right cost/realism trade.

### 2.5 Digging and deforming height fields: prior art and a concrete 1D pointer

**Sumner, O'Brien & Hodgins (1999)** [F19]:
- Collision: ray from column bottom to top; if it hits a rigid object, lower the column top to the intersection.
- Displacement: material from contacted columns is compressed by fraction `α` (their `compression` parameter) or distributed to the **first ring of non-contact columns** using a contour map (in 2D, 8-connected in their examples for smoother results; in 1D this is two side columns).
- Erosion: for each adjacent pair with slope > `θ_out` (or `θ_in` next to the object), move material downslope; `Δh_a` is the average height difference over violating neighbours, multiplied by fractional constant `σ` and distributed among downhill neighbours; repeat until all slopes < `θ_stop` [F19, eqs. 1–2]. The four parameters `θ_in`, `θ_out`, `σ` (roughness), `θ_stop` (liquidity) plus compression `α` control the material.
- Published parameter table [F19, Table 1]: sand `θ_in=0.8, θ_out=0.436, σ=0.2, θ_stop=0.8, α=0.3`; mud `1.57, 1.1, 0.2, 1.1, 0.41`; **snow `1.57, 1.57, 0.2, 1.57, 0.0`**. In other words, Sumner's snow holds vertical walls (90°) and compresses completely (`α=0`), and they explicitly say running in snow produces clumps rather than particles [F19]. That is a useful reference point: pure snow does not need a low repose angle unless it is melting/granular; for a playful overlay, use an intermediate slope.
- Implementation/performance: 1 cm cells, 2048×1024 and 4096×512 virtual grids, only active regions simulated; 37,000 active columns of 90,000 stored in the hash table; a 3 s simulation took <2 minutes on a 195 MHz MIPS R10000 in 1999 [F19].
- Particle generation: each contacting triangle picks up volume `area * adhesion`; when it leaves the ground, volume falls off exponentially with half-life parameter `h` (`Δv = v(e^{-(t-t_c+Δt)/h} - e^{-(t-t_c)/h})`), count `n = Δv/φ`; initial position uniform on the triangle; initial velocity = object linear + angular×position plus random perturbation; creation probability based on `(|p̈0|/s)^γ > ρ`; creation time randomized within the timestep [F19]. It adds particle volume back to the column it hits.

**Alvarado et al. (2022)** [F20]:
- Treats terrain cells as compressible rods in the loose top layer `L0`; stress `σ = F_perp/A_contact`; target compression `ΔL = σ L0 / E` where `E` is Young's modulus; compression accumulates plastically, limited per frame by `c_frame = min(Δt/τ * ΔL, ...)` so it is frame-rate independent via time constant `τ` [F20, eqs. 9–11].
- Lateral displaced volume from Poisson's ratio: imposed uniaxial compression gives `V1 - V0 = -(1-2ν) V0 ΔL/L0`; the volume not accounted for by pure compression is `ΔV = V1 - V_c1 = 2ν V0 ΔL/L0` (their eq. 12; `ν=0.5` means incompressible, all volume moves sideways; `ν=0` means all compression). They distribute `ΔV` uniformly over a contour ring of diameter `r_contour` around the contact, with a per-frame target blend, and display a Gaussian-blurred version while keeping the uniform accumulated height for volume conservation [F20].
- Results: full prototype at ~65 fps on a laptop CPU for 256² grid at 4 cm cells and ~30 fps at 2 cm cells [F20]. Their key idea — separate compression from lateral volume and use exponential target blending — maps directly to a pointer overlay.

**Game implementations I could verify.**
- **Batman: Arkham Origins (GDC 2014, Colin Barre-Brisebois)** [F22]: runtime deformation is a low-resolution render-to-texture **displacement heightmap** per snow surface. A cheap orthographic camera frustum renders deforming actors/objects with a white material; the result is blurred with a 4-tap bilinear filter and added/subtracted into a ping-pong heightmap; the shading material blends snow/non-snow and uses relief mapping. Two materials (deformed/undeformed), 2 MB budget, deallocation when unseen. This is rendering-only: no volume conservation, no soil physics, no berms. Useful for cheap footprint trails, not for "move snow with cursor" mass.
- **God of War Ragnarok (GDC 2023, Paolo Surricchio, Santa Monica Studio), “Reinventing the Wheel for Snow Rendering”** [F23]: abstract describes rewriting the snow displacement rendering solution, previous/current implementation details, limitations, and artist controls. I only have the abstract; no equations or physics numbers. It confirms that major games invest in displacement rendering, but does not give a public digging algorithm.
- **The Last of Us Part II (GDC 2021, Artem Kovalovs, Naughty Dog)** [F24]: abstract describes screen-space particle simulation on static/moving geometry, with snow falling onto moving surfaces and sticking, written into render targets, built for strict performance. Again particle/render-target effects, not a heightfield excavation solver.
- **Noita (GDC 2019, Petri Purho)** [F25]: 2D pixel falling-sand engine; 64×64 chunks with dirty rectangles; four checkerboard update rounds over chunks, each round launched on a thread pool, to avoid races on a single buffer; an updated pixel can move up to 32 px; world streaming. Great automaton, wrong representation for 1D piles.
- **Rise of the Tomb Raider, Red Dead Redemption 2, Horizon Zero Dawn, and Onoue & Nishita's “Virtual Sandbox” / Li & Moshell's soil slippage:** I found GDC/Vault entries only for the talks above; I did not find a verifiable technical talk/paper with equations for these specific snow systems, and the two older papers are closed (metadata only: [F35], [F36]). Treat their gameplay footage as a visual target, not as a source of formulas. Do not infer "what they do" from memory.
- **Journey's sand (SIGGRAPH 2012 talk)** [F34]: the slide deck I extracted is rendering-focused (Oren–Nayar diffuse, glitter/specular, detail heightmaps, anisotropic masks); it does not provide a soil deformation/slumping model, so it is not a source for digging physics.

**A concrete pointer kernel for the overlay (own design combining the above).**
Coordinates: x right, y down in screen pixels; column `i` at `x_i`, width `dx=4 px`; pile surface `top_i = ground_y - h_i`. Pointer disk center `(p_x,p_y)`, radius `R ≈ 14 px` (current footprint). `v_p = (vx,vy)` smoothed pointer velocity in px/s.

1. **Overlap:** for each `i` with `|x_i - p_x| < R`:
   `a_i = sqrt(R² - (x_i-p_x)²)`; disk spans `[p_y-a_i, p_y+a_i]`;
   `ov_i = max(0, min(ground_y, p_y+a_i) - max(top_i, p_y-a_i))`.
   Horizontal edge weight `w_i = clamp(min(x_i+dx/2, p_x+R) - max(x_i-dx/2, p_x-R), 0, dx)/dx`.
   This handles a pointer cutting from above (removes a circular notch) or digging into a face.
2. **Cut & compression:** `V_cut = dx * Σ w_i*ov_i`; `h_i ← max(0, h_i - ov_i)` for contacted columns. Choose `p_lat = clamp(2*nu_eff, 0, 1)` (snow 0.4–0.7; petals 1.0; packed snow 0.2–0.3). `V_lat = p_lat * V_cut`; `V_comp = V_cut - V_lat` is retained as compacted snow (add to a `density` or `compaction` diagnostic if you need total mass; with `p_lat=1`, `V_lat=V_cut` and visual volume is exact).
3. **Berms:** contact index interval `[iL,iR]`. Outside it, build a left kernel on `iL-1, iL-2,...` and right kernel on `iR+1,...` using `K(d) = exp(-d²/(2σ²))`, `d` = distance in px from the contact edge, `σ ≈ 6 px`, truncated at 3σ (≈18 px; ~5 columns) and normalized to 1. Velocity bias `b = clamp(vx/600, -0.75, 0.75)`; right share `(1+b)/2`, left `(1-b)/2`. Add `V_lat * share * K_i / dx` to `h_i` of berm columns. If a side has no columns (screen edge), send its share to the other side's kernel or to throw.
4. **Throw split:** `f_throw = clamp((|v_p| - 300)/900, 0, 0.6)` (optionally also increase with cut rate). Convert `V_lat * f_throw` into clumps (finding 5); subtract it from the berm volume. The rest goes to berms. For a soft slow press, `f_throw=0`, giving a neat bermed footprint; a fast swipe throws a visible spray.
5. **Cohesion check:** after lowering, inspect the two wall edges. If wall height `≤ H_c`, mark that edge as cohesive-held (skip limiter there until disturbed); if `> H_c`, hand the excess to a slab/chunk event (convert a contiguous 4–12-column slab top to clumps, mass from the columns) before resuming. The pointer should not cut a clean circular hole through a cohesive slab; it should crack a chunk.
6. **Bookkeeping:** update `M_total` ledger. If `p_lat=1`, `Δ(dx Σh) + Δ(airborne area) = 0` every step; if `p_lat<1`, `Δ(dx Σh) + Δ(compaction) + Δ(airborne)=0`. In debug builds assert this every 60 fixed steps. This is exactly the "displacement to a rim" of Sumner [F19] plus the Poisson split of Alvarado [F20], reduced to O(R/dx) columns.

**Why not a decay multiplier?** Current code multiplies columns in 14 px by a decay factor, regardless of height; that removes snow without moving it and creates vertical walls. The kernel above replaces it with a conservative operation; the only extra state is the airborne mass and optional compaction.

### 2.6 Thrown snow: sizes, counts, launch, break-up, re-deposition; PBD/automata/MPM numbers

**What the sources actually give.**
- Sumner: equal-volume particles `n = Δv/φ`, random launch perturbation, volume returned to the hit column; snow animations in their paper used **no particles** because running in snow produced clumps rather than particles [F19].
- Loam: thrown ground partly as **lumps of 3–10 grains' worth**, splitting a lump in two at a breaking speed and into single grains at twice that speed; pieces share the lump's ground exactly; `ClumpSettings` controls share of thrown volume that becomes lumps, grains-per-lump, and breaking impact speed (cohesive materials hold better); rubble never lumps; grains sleep, flatten and are absorbed back into the grid [F21]. Performance (Unity Burst jobs, editor, safety off, median): 8,000 grains in flight 0.60 ms; 16,000 0.96 ms; 32,000 1.74 ms; 16,000 settling 0.91 ms; 2,000 crumbs going in 0.23 ms; splitting a step into BeginStep/EndStep with other work between reduces blocking to 0.05–0.14 ms [F21]. This is 3D voxel/Unity but shows what a good position-based granular layer costs.
- Noita: falling-sand pixels, 64×64 chunks, dirty rects, four checkerboard rounds [F25].
- MPM: 3D movie-scale numbers above; MLS-MPM 88-line demo 80×80 grid, 1500 particles, `dt=1e-4`, 10 substeps per drawn frame [F27].
- PBD: position-projection constraints, stability independent of timestep but more solver iterations for stiff contacts [F28].

**Recommended clump budget for the overlay (700 cap).**
- Use area as mass; size distribution: by count 70% r=1–2 px, 25% r=2–4 px, 5% r=4–6 px. Mean area ≈25 px². At 700 clumps max, in-flight area ≈17,500 px², about 9% of a 480-column × 100 px average pile (192,000 px²) — visually plenty. Spawn counts from the thrown volume, never >700; if over, merge the two smallest clumps (sum areas, mass-weighted position) or stop throwing and route the rest to berms.
- Launch velocity (px/s): `v = 0.9*v_pointer + (0, -u_up) + radial*U(-40,40)`, `u_up = 60 + 0.2*|v_pointer|` capped at ~220; `v` capped at 1200 px/s. For a pointer at 600 px/s rightward, clumps leave at ~540 px/s right, ~180 px/s up, hit ground after ~0.35 s, travel ~190 px. Gravity 800–1000 px/s².
- Break-up: impact speed `>350 px/s`: split into 2 equal-area pieces with velocities reflected/damped and separated slightly; `>700 px/s`: split into individual grains (area each `A/N` with N≈3–6); always sum areas to A. In-air breakup is optional (e.g., if a clump passes through a fast pointer again, or after a lifetime) but not needed.
- Landing: at `p.y + r >= top(x)`, add `A` to the hit column through a normalized 3-tap `[0.25,0.5,0.25]` kernel (heights add `A*w_i/4`); if the column is near a row boundary, use nearest row; if the clump is outside the row horizontally, deposit at the clamped edge column or track `escaped_mass`, never delete silently.
- Powder puffs: 0 mass sprites (pooled, e.g. 64); spawn 1–2 at impacts with speed >250 px/s; radius 4–10 px, lifetime 0.25–0.45 s, alpha fade, slight upward drift; optional tiny `r<1 px` grains with explicit mass if you want sparkle. This keeps mass conservation exact and the clump cap meaningful.
- Clump-clump collisions: skip. Heightfield collision only. If you later want clumps to pile visibly on each other, use a tiny 2D spatial hash and PBD contact projection for clumps only (Loam does full 3D particles with Burst; for 700 clumps in a 1D overlay it is not necessary).

**Why MPM/automata are not affordable/useful.**
- MPM snow [F26]: 2.1–35.7 min/frame for 3×10⁵–7.5×10⁶ particles on 8 cores in 2013; even a rough 50× hardware speed-up would leave the smallest example at seconds per frame. 2D MLS-MPM 88 lines [F27] scales down to 1,500 particles/80² grid and 10 substeps per drawn frame, but it computes deformation gradients, SVD/clamping, quadratic P2G/G2P, and has no notion of the existing 1D heightfield renderer. For 700 clumps, ballistic integration + heightfield collision is ~700× O(1) per step (microseconds in Rust, no graph allocation if SoA), with no grid.
- Falling-sand [F25]: Noita's engine is optimized for a huge destructible 2D pixel world (64×64 chunks, dirty rects, 4-color scheduling, up to 32 px move per pixel); for a 1D column pile the same behavior is already captured by a height field plus rolling layer. Adding a pixel grid would duplicate state, break the 4 px column shading, and cost a second collision representation. Reject for the pile; at most use a local tiny pixel patch for decorative crumbs, which is not worth the complexity.
- PBD [F28]: useful for deformable solids/cloth or clump-clump stacking, not for free-flying 2D discs. A clump only needs position, velocity, area, radius; heightfield collision and splitting are easier and cheaper without PBD. Skip.

### 2.7 Time-stepping details and frame-rate independence

Gaffer's accumulator pattern [F29] in concrete form for this program:
```
h = 1.0 / 120.0                  // fixed simulation step, seconds
acc = 0.0
prev_h[row] = cur_h[row]         // copy before stepping
for each render frame:
    frame_dt = now - last; last = now
    acc += min(frame_dt, 0.25)   // clamp spiral of death
    steps = 0
    while acc >= h and steps < 5:
        step_all_rows(h)         // uses fixed h; includes fixed sweep count / HK CFL
        prev_h = cur_h
        acc -= h
        steps += 1
    if steps == 5 and acc >= h:
        acc = 0.0                // drop excess; simulation slows under extreme load
    alpha = acc / h              // [0,1)
    render_h = lerp(prev_h, cur_h, alpha)
```
- At 30 fps, `frame_dt≈33.3 ms`: four 1/120 steps per frame. At 60 fps: two. At 144 fps: normally zero or one, with `alpha` interpolating between the last two states. The visible evolution is the same in simulation time; no step depends on `frame_dt`.
- If using 30 Hz pile updates, use `h=1/30` and the same loop; at 144 fps you get one update every ~4.8 frames and interpolation keeps pile tops smooth. But the rolling layer prefers 120 Hz because of CFL (`beta≈100 col/s`); 30 Hz would force a smaller `beta` or larger numerical diffusion.
- Fixed `h` also makes the melting/deposition terms clean: an exponential decay with time constant `tau` becomes `x *= exp(-h/tau)` per step (exact, independent of fps), and continuous source/snow growth becomes `rate*h`.
- Pointer events: capture the pointer path segment over the render frame; for each fixed step `k`, evaluate the pointer at fractional time and run the digging kernel there. If the pointer moved 30 px in one 144 fps frame, do not apply a 30 px disk in one step; interpolate it across steps (or substep the segment). This keeps removed volume independent of fps and avoids tunnelling. The pointer velocity used for launch/bias should be a low-pass filtered velocity with a fixed time constant (`v_filt += (v_raw - v_filt)*(1-exp(-h/tau_v))`), not a per-frame difference.
- Rendering interpolation of heights: if the renderer rebuilds a row mesh each frame while disturbed, interpolate heights; if it only rebuilds at 4 Hz, interpolation is less important but still nice for freshly landing clumps/flakes. Do not interpolate the clump positions if the clump simulation runs at render rate; if clumps use the fixed step, interpolate them too or use analytic ballistic position at render time.

---

## 3. Dead ends and myths

1. **"The O(n) distance transform gives the avalanche reach / final slope profile."** It gives the greatest s-Lipschitz **minorant** `g_i = min_j(h_j + s|i-j|)` or least **majorant**, not a mass-conserving avalanche. It throws away or invents mass; in a pile it turns a cliff into a cone envelope below the original, which is not where the snow went. Use it for clamping/envelopes or as a solver initialization, not as the final limiter. [F1]
2. **"Just run the existing Gauss–Seidel limiter with a smaller dt."** The scaling `min(10*dt,0.5)` is what makes behavior frame-rate dependent and slow; the full half-excess update is already stable and mass-conserving. Sequential order still biases the result (3-cell `[0,10,0]` → asymmetric `[4.333,3.333,2.333]` instead of `[3,4,3]`), so fix the update/order or use ADMM if symmetry matters. [own tests]
3. **"Projected diffusion / local projection is a fast exact solver."** Finzi Vita's own 1D table shows N iterations for full-support growth but N² for reduced-support piles (N=101: 1641 iterations, 3.78 s on 2005 CPU); local projection alone is not height-independent. [F2]
4. **"BCRE is the simplest two-layer model."** The simplified BCRE equations with constant drift `v_d` and linear exchange form nonlinear shocks (`t_s=-1/(γ R'_{0,max})` [F10]) and need diffusion; variable-velocity versions have mass-conservation pitfalls [F9]. HK's slope-dependent velocity and conservative upwind flux are a better fit for a heightfield.
5. **"Savage–Hutter is the standard snow avalanche model, so use it."** It is a 2D depth-averaged continuum system with earth-pressure coefficients, momentum, and Voellmy/Coulomb friction; implementing it for a 1D decorative overlay is large overkill. HK gives the visible rolling layer for a fraction of the code. [F11][F12]
6. **"Use 2D MPM / falling-sand / PBD for realistic snow."** MPM snow is minutes/frame at 10⁵–10⁶ particles in 3D [F26]; the 88-line 2D MLS-MPM demo is 1500 particles on an 80² grid with 10 substeps per drawn frame [F27], still more than the whole overlay needs and awkward to couple to a 1D pile. Noita's falling-sand automaton is a 2D pixel-world technique [F25]; PBD [F28] is not needed for ballistic clumps. Use ballistic clumps + heightfield + rolling layer.
7. **"Batman's snow is a deformable ground simulation."** The GDC 2014 talk is a runtime **displacement heightmap** rendering technique (orthographic render of actors to a white texture, 4-tap blur, ping-pong add/subtract, relief mapping, 2 MB budget); it has no physics or mass conservation [F22]. Great reference for trails/footprints, not for moving snow.
8. **"Scorched Earth / Worms dirt falling is a documented heightfield slump algorithm."** I did not find a primary technical description. The gamedev StackExchange accepted answer for Scorched Earth-style terrain points to midpoint displacement for generation, with only a commenter's belief that steep hills make dirt fall [F31]; I found no primary description of Worms-style terrain collapse either. Do not rely on the folklore.
9. **"Rise of the Tomb Raider / Red Dead Redemption 2 / Horizon Zero Dawn have published snow digging papers."** I found no GDC Vault session or open paper with equations for those specific snow systems (GDC Vault keyword searches turned up only the Batman, God of War Ragnarok rendering, TLOU2 particle, and Journey sand rendering talks). I did not verify their internals; do not cite memory as fact. Onoue & Nishita's "Virtual Sandbox" and Li & Moshell's "Modeling soil" are closed in the indexes I checked (metadata only: [F35], [F36]), so I cannot report their algorithms from primary text.
10. **"A vertical cut in snow behaves like dry sand."** Sumner's snow parameters use 90° slopes and full compression [F19]; dry-sand angle of repose is different from cohesive snow; a 90° wall must be supported by a cohesion/fracture criterion (Culmann) rather than a global slope limit. Using only a single repose slope either turns snow into sand or prevents any steep cut.

---

## 4. Obscure gems

- **Finzi Vita, “Numerical simulation of growing sandpiles” (PoS, 2006)** [F2] is an open, compact paper with both the projected-diffusion scheme (control variable routing source along critical slopes) and the explicit upwind two-layer HK scheme, plus an N vs iteration/CPU table that tells you exactly why local projection is not enough. Its equations are directly reusable.
- **Alamino & Prado, “Some considerations about the BCRE model” (arXiv 2001)** [F9] is a careful critique of mass conservation in BCRE, with a corrected conservative set and an operator-splitting integration recipe (Crank–Nicolson for diffusion, Lax–Wendroff for advection); useful if you go the BCRE route.
- **Willibald et al. 2020 snow angle-of-repose experiments** [F13] give an actual temperature/shape empirical model with parameters (`α_gb≈20°`, `A=13.3°`, `C=1.2 eV`, `B=1.5×10²³`) and measured `Δα_c` 1.5–9.4°, which is rare quantitative data for snow cohesion/repose.
- **Loam (open-source Unity project, MIT)** [F21] is a modern, unusually complete diggable-ground implementation: active-set soil simulation at 20 ticks/s, angle of repose + cohesion height per material, grains/lumps, clump splitting at one and two times a breaking speed, two-half-step scheduling, concrete millisecond timings, and an explicit edge-spill counter. Even though it is 3D voxel/Unity rather than 1D, the feature list and numbers are a strong design reference.
- **The MLS-MPM 88-line demo (MIT)** [F27] is a tiny, readable 2D MPM implementation (80² grid, 1500 particles, quadratic kernels) — the best way to see why MPM is overkill for this task, and a useful testbed if you ever want to prototype a snowball.
- **SideFX Houdini HeightField Slump documentation** [F30]: Houdini's commercial terrain node explicitly distinguishes Smooth vs Granular slump, says it “calculates and applies the effect of slumping all at once” unlike iterative erosion, and exposes “Repose Angle”, “Spread Iterations”, “Spread Rate”, “Entrainment Rate”, “Quantization” (chunky flow) and “Allow Material Outflow” (off = material accumulates at the edge). It is closed-source, but the parameterisation is a good checklist for a game heightfield slump feature.
- **Gaffer's “Fix Your Timestep!”** [F29] remains the clearest concise statement of fixed-step accumulator + interpolation + frame-time clamp; the exact 0.25 s clamp and `alpha = accumulator/dt` are worth copying.
- **Snow MPM technical report/paper PDFs on Disney Animation's publication page** are open and include the full 8-core Xeon table (2.1–35.7 min/frame) [F26]; this is the number to show anyone who suggests full MPM for a desktop overlay.

---

## 5. Sources

| ID | Source | Label | What it gave |
|---|---|---|---|
| F1 | Felzenszwalb & Huttenlocher, “Distance Transforms of Sampled Functions”, Theory of Computing 8 (2012), https://cs.brown.edu/people/pfelzens/papers/dt-final.pdf | [read] | O(n) linear-time lower-envelope/min-convolution algorithms; confirms distance transform is envelope, not mass-conserving projection. |
| F2 | S. Finzi Vita, “Numerical simulation of growing sandpiles”, PoS(CSTNA2005)010 (2006), https://pos.sissa.it/018/010/pdf | [read] | Projected-diffusion scheme with N–N² iteration table; HK two-layer equations, explicit upwind scheme and `dt=0.005, dx=0.01` test; references to Prigozhin/Evans. |
| F3 | L. Prigozhin & B. Zaltzman, “On two continuous models for the dynamics of sandpile surfaces”, arXiv:cond-mat/0005239 (2001), https://arxiv.org/abs/cond-mat/0005239 | [read] | Variational inequality for sandpile growth; BCRE vs variational model; mass flux and critical slope constraint. |
| F4 | J. W. Barrett & L. Prigozhin, “Sandpiles and superconductors: dual variational formulations for critical-state problems”, arXiv:cond-mat/0412648 (2004), https://arxiv.org/abs/cond-mat/0412648 | [read] | Dual formulation for the flux (`φ(q)=k∫|q|`), regularized `|q|_ε`, Raviart–Thomas/SOR numerical approach. |
| F5 | S. Dumont & N. Igbida, “On a dual formulation for the growing sandpile problem”, HAL hal-01113763 (2009), https://hal.science/hal-01113763/document | [read] | Implicit-Euler dual formulation and Monge–Kantorovich connection. |
| F6 | S. Finzi Vita, “A numerical study of a two-layer model for the growth of granular matter in a silo”, arXiv:1512.09066 (2016), https://arxiv.org/abs/1512.09066 | [read] | Hadeler–Kuttler two-layer equations with `beta`, `gamma`, `alpha`; boundary conditions; explicit finite-difference scheme. |
| F7 | A. Aradian, E. Raphaël & P.-G. de Gennes, “Surface flows of granular materials: a short introduction to some recent models”, arXiv:cond-mat/0112227 (2001), https://arxiv.org/abs/cond-mat/0112227 | [read] | Clean BCRE equations (`h_t=-E`, `R_t=v_d R_x+E`), `E=γR(θ-θ_n)`, saturated thick-flow form, mass/momentum discussion. |
| F8 | J.-P. Bouchaud, M. Cates, J. Ravi Prakash & S. Edwards, “A model for the dynamics of sandpile surfaces”, J. Phys. I France 4 (1994) 1383, https://hal.science/jpa-00247000v1/file/ajp-jp1v4p1383.pdf | [read, OCR] | Original BCRE rolling/static model; diffusion/curvature terms; metastability and hysteresis remarks. |
| F9 | R. C. Alamino & C. P. C. Prado, “Some considerations about the BCRE model for granular flow”, arXiv:cond-mat/0108209 (2001), https://arxiv.org/abs/cond-mat/0108209 | [read] | Critique of BCRE mass conservation, corrected conservative equations, operator-splitting integration recipe. |
| F10 | T. Emig, P. Claudin & J.-P. Bouchaud, “Exact solutions of a model for granular avalanches”, arXiv:cond-mat/9908167 (2000), https://arxiv.org/abs/cond-mat/9908167 | [read] | Scaled BCRE equations, characteristic speeds, shock time `t_s=-1/(γR'_{0,max})`, γ≈100 Hz remark. |
| F11 | R. Li & X. Zhang, “A finite volume scheme for Savage–Hutter equations on unstructured grids”, arXiv:1906.02937 (2019), https://arxiv.org/abs/1906.02937 | [read] | 2D Savage–Hutter equations, earth-pressure coefficients, eigenvalues, upwind/HLL/MUSCL finite-volume context. |
| F12 | S. Hergarten, “MinVoellmy v1: a lightweight model for simulating rapid mass movements based on a modified Voellmy rheology”, GMD 17 (2024) 781, https://gmd.copernicus.org/articles/17/781/2024/gmd-17-781-2024.pdf | [read] | Voellmy friction `τ=μσ+ρg v²/ξ`; explicit upstream scheme; CFL `C<1` recommended 0.5; implicit friction step. |
| F13 | C. Willibald, H. Löwe, T. Theile, J. Dual & M. Schneebeli, “Angle of repose experiments with snow: role of grain shape and cohesion”, J. Glaciology 66 (2020) 658, https://doi.org/10.1017/jog.2020.36 | [read] | Snow/glass/ice angle-of-repose experiments; empirical `α(c,T)` model with `α_gb≈20°`, `A=13.3°`, `C=1.2 eV`, `B=1.5×10²³`; `Δα_c` 1.5–9.4°; densities 267–559 kg/m³. |
| F14 | O. Abe, “Shear strength and angle of repose of snow layers including graupel”, Annals of Glaciology 38 (2004), https://doi.org/10.3189/172756404781815149 | [read] | Graupel snow angle of repose 45±2°; shear-frame strength about one third of dry new snow at same density. |
| F15 | R. A. Sommerfeld, “The relationship between density and tensile strength in snow”, J. Glaciology (1971), https://doi.org/10.3189/S002214300002205X | [read] | Maximum centrifugal tensile strength envelope `log10 σ_m = -4.3 + 3 log10 ρ` (σ in 10² N/m², ρ in kg/m³). |
| F16 | J. Lee & H. J. Herrmann, “Angle of repose and angle of marginal stability: molecular dynamics of granular particles”, arXiv:cond-mat/9211016 (1993), https://arxiv.org/abs/cond-mat/9211016 | [read] | Distinct `θ_R`, tilting angle `θ_T` (typically a few degrees), `θ_MS`; `θ_MS=arctan(3µ)` in their approximation; piles are stable below marginal slope. |
| F17 | S. Harvey et al., “The role of slope angle in skier-triggered slab avalanche release”, 2026, https://doi.org/10.15788/1790098416 (PDF: https://www.dora.lib4ri.ch/wsl/dload/wsl:44493/PDF/view) | [read] | Dry-slab release mainly 30–45°, most 35–40°; effective friction angle ~30°; slope vs snowpack caveat. |
| F18 | J. Salençon, “About the critical height of a vertical cut”, C. R. Mécanique 352 (2024) 269, https://doi.org/10.5802/crmeca.276 | [read] | Yield-design analysis of vertical cut; `tan(π/4+φ/2)` factor and critical-height context. |
| F19 | R. W. Sumner, J. F. O'Brien & J. K. Hodgins, “Animating Sand, Mud, and Snow”, Computer Graphics Forum 18(1) (1999), arXiv:2302.08683, https://arxiv.org/abs/2302.08683 | [read] | Displacement to first non-contact ring, compression parameter, erosion equations, snow/mud/sand parameter table, particle generation/volume return, 1999 performance. |
| F20 | E. Alvarado, C. Paliard, D. Rohmer & M.-P. Cani, “Real-Time Locomotion on Soft Grounds With Dynamic Footprints”, Front. Virtual Real. 3 (2022), https://doi.org/10.3389/frvir.2022.801856 | [read] | Hooke-rod compression, plastic accumulation, Poisson lateral volume `2ν A ΔL`, per-frame blending, 65 fps at 256²/4 cm. |
| F21 | Loam — diggable ground for Unity, README, https://github.com/DmitriyBagrov92/loam (MIT) | [read] | Features: active-set soil ~20 ticks/s, angle of repose/cohesion per material, clumps of 3–10 grains, split at break speed and twice, mass return, 8k/16k/32k grain timings, edge spill counter. |
| F22 | C. Barre-Brisebois, “Deformable Snow Rendering in Batman: Arkham Origins”, GDC 2014, https://gdcvault.com/play/1020177/Deformable-Snow-Rendering-in-Batman ; transcript: https://www.youtube.com/watch?v=87rg95XBalE | [read] | Runtime render-to-texture displacement heightmap, orthographic white render, 4-tap blur, ping-pong add/subtract, 2 MB budget, relief mapping; no physics/mass. |
| F23 | P. Surricchio, “Advanced Graphics Summit: Reinventing the Wheel for Snow Rendering”, GDC 2023, https://gdcvault.com/play/1028917/Advanced-Graphics-Summit-Reinventing-the | [abstract] | Santa Monica Studio rewrote snow displacement rendering; previous/current solutions, limitations, artist controls; no public equations in abstract. |
| F24 | A. Kovalovs, “Enhancement of Particle Simulation Using Screen Space Techniques in ‘The Last of Us Part II’”, GDC 2021, https://gdcvault.com/play/1027356/Enhancement-of-Particle-Simulation-Using | [abstract] | Screen-space particle simulation on static/moving geometry; snow sticking, render targets, strict performance. |
| F25 | P. Purho, “Exploring the Tech and Design of Noita”, GDC 2019, https://www.youtube.com/watch?v=prXuyMCgbTc | [read, transcript] | Falling-sand simulation; 64×64 chunks, dirty rects, four checkerboard update rounds, single buffer, 32 px move reach, thread pool, streaming. |
| F26 | A. Stomakhin, C. Schroeder, L. Chai, J. Teran & A. Selle, “A Material Point Method for Snow Simulation”, ACM TOG 32(4) (2013), https://media.disneyanimation.com/uploads/production/publication_asset/94/asset/SSCTS13_2.pdf | [read] | 3D elasto-plastic MPM, semi-implicit dt≈0.5e-3 vs explicit 1e-5, 4–10 particles/cell, 10–30 CG iterations, 3×10⁵–7.5×10⁶ particles, 2.1–35.7 min/frame on 8-core Xeon. |
| F27 | Y. Hu et al., “A Moving Least Squares Material Point Method…”, MLS-MPM 88-line implementation/README, https://github.com/yuanming-hu/taichi_mpm (MIT) | [read] | 2D 88-line MPM: 80² grid, 1500 particles, quadratic kernels, dt=1e-4, frame_dt=1e-3 (10 substeps), update loop. |
| F28 | M. Müller, B. Heidelberger, M. Hennix & J. Ratcliff, “Position Based Dynamics”, VRIPHYS 2006 / JVCIR 2007, https://matthias-research.github.io/pages/publications/posBasedDyn.pdf | [read] | Position-projection constraint solver, Gauss–Seidel constraint iterations, stability independent of timestep, collision handling. |
| F29 | G. Fiedler, “Fix Your Timestep!”, Gaffer On Games (2004), https://gafferongames.com/post/fix_your_timestep/ | [read] | Fixed-step accumulator, semi-fixed timestep, spiral of death, 0.25 s frame-time clamp, `alpha=accumulator/dt` interpolation. |
| F30 | SideFX, “HeightField Slump” documentation (Houdini 22.0), https://www.sidefx.com/docs/houdini/nodes/sop/heightfield_slump.html | [read] | Commercial heightfield slump: all-at-once, Smooth/Granular modes, Repose Angle, spread iterations/rate, quantisation, entrainment, outflow toggle. |
| F31 | GameDev StackExchange, “How do I generate terrain like that of Scorched Earth?”, https://gamedev.stackexchange.com/questions/9384/how-do-i-generate-terrain-like-that-of-scorched-earth | [read] | Accepted answer recommends midpoint displacement for terrain generation; one answer's remark that Scorched Earth makes steep dirt fall is a belief, not a verified algorithm. |
| F32 | J. Dillon & K. Hammonds, “Brief Communication: Initializing RAMMS with High Resolution LiDAR Data for Avalanche Simulations”, The Cryosphere (2021), https://tc.copernicus.org/preprints/tc-2020-368/tc-2020-368.pdf | [read] | RAMMS uses depth-averaged equations with Voellmy–Salm friction; their simulations used snow density 300 kg/m³ and 5% momentum stopping threshold. |
| F33 | B. Jákó & B. Tóth, “Fast Hydraulic and Thermal Erosion on the GPU”, CESCG 2011, http://old.cescg.org/CESCG-2011/papers/TUBudapest-Jako-Balazs.pdf | [read] | Thermal/talus slumping: move at most `ΔS=a*H/2` per cell per iteration to lower neighbours above talus angle, via virtual pipes; GPU vs CPU ms/iteration table (1024²: 15.47 ms GPU vs 1647 ms CPU). |
| F34 | J. Edwards, “Sand Rendering in Journey”, Advances in Real-Time Rendering, SIGGRAPH 2012, https://advances.realtimerendering.com/s2012/thatgamecompany/SandRenderingInJourney_thatgamecompany.pptx | [read, slides] | Rendering-focused deck: Oren–Nayar diffuse, specular/glitter, detail heightmaps; no digging/slumping physics. |
| F35 | K. Onoue & T. Nishita, “Virtual Sandbox”, Pacific Graphics 2003, https://doi.org/10.1109/pccga.2003.1238267 (see also “An Interactive Deformation System for Granular Material”, CGF 2005, https://doi.org/10.1111/j.1467-8659.2005.00828.x) | [snippet] | Closed access in OpenAlex; metadata only, no algorithm read. |
| F36 | X. Li & J. M. Moshell, “Modeling soil: realtime dynamic models for soil slippage and manipulation”, SIGGRAPH 1993, https://doi.org/10.1145/166117.166162 | [snippet] | Closed access in OpenAlex; metadata only, no algorithm read. |
