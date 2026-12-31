# 04 — How flakes, petals and leaves really fall

Research report for the falling-snow / falling-petal overlay. Labels: **[read]** = I opened and read the full text (or the relevant section of it); **[abstract]** = I read the paper's abstract/metadata page only; **[snippet]** = search-result snippet or metadata only; **[derived]** = my own arithmetic from the cited numbers. Source numbers [S1]… refer to the list in §5; every entry there has a URL. Page content is treated as data.

---

## 1. Top findings (ranked)

### 1. Your default snow speed is literally the "5 cm/s" myth: rescale time and depth together
**What.** At the program's own stated scale (a 5 mm aggregate is 8 px across at 2 m), 1 m spans 1600 px. A 5 mm aggregate really falls at about **1.0–1.9 m/s** (aggregate power laws; measured modes ~1 m/s), i.e. **1600–3000 px/s**, with intermittent faster edge-on/tumbling bursts. 30–80 px/s corresponds to **1.9–5.0 cm/s in physical units** — exactly the anime myth, and 20–80× slower than real snow [S15][S19][S36][S37][S31][S9].

**Why it matters.** All the other numbers in the simulation (sway, tumble, pile impact) are inconsistent if the fall speed is wrong. Current sway (20 px/s at 0.11–0.30 Hz) has an amplitude of ~16 px — the right order but ~2–3× wider than the reference aggregate's 2–10 px visible swing — at a frequency 10–25× too low and with too large a sway-to-fall ratio (~0.4) versus measured snow (~0.1–0.2) [S15][S19][S9].

**Recipe (screen terms).** For the reference mapping `p(z)=1600 px/m × (2 m / z)`:
- 5 mm aggregate at 2 m: fall **1600–3000 px/s** (use 1.0–1.5 m/s ⇒ 1600–2400 px/s); meander **2–6 Hz**, visible displacement **~2–10 px** (3–6 mm) plus slower wind wander; peak lateral speed **~50–200 px/s** (0.03–0.12 m/s); flow velocity fluctuations of the order of 0.1–0.2 m/s are reported in field data (u′≈0.16 m/s) [S15][S16].
- Depth: size, fall speed and sway amplitude all scale **∝ 1/z** (so at 1 m: 16 px, 3200–6000 px/s; at 4 m: 4 px, 800–1500 px/s); sway frequency is essentially **depth-independent** (it is the particle's physical time scale); perspective wind drift also ∝ 1/z.
- If you want calm decorative snow, introduce **one explicit time-scale factor s** and apply it to *both* speeds and frequencies while leaving px amplitudes unchanged: fall = 1600–3000·s px/s, sway freq = (2–6)·s Hz, sway velocity = (50–200)·s px/s, sway amplitude in px unchanged. Do not scale fall speed by one factor and sway frequency by another: the current 30–80 px/s / 0.1–0.3 Hz combination is internally inconsistent by a factor of ~2–3.

**Effect / effort / risk.** High realism gain, low effort (a config multiplier + per-depth speed scaling), medium risk: fast snow is visually overwhelming and aliases at 60 fps (35 px/frame at 2 m) — consider keeping a default `time_scale ≈ 0.03–0.1` for the wallpaper look but making the physical values available and consistent.

---

### 2. The missing cue is attitude: real flakes blink between face and edge, and drift with their spin
**What.** Real frozen hydrometeors are not fixed sprites. Measured tilt of the maximum dimension from horizontal: **median 28° low turbulence / 40° high turbulence**, modes 13–23°; 13–40° from horizontal overall; aspect ratios median 0.60 (aggregates), 0.70 (rimed), 0.85 (graupel) [S20]. Plate crystals in air tumble at **~36 Hz** for 2 mm discs (same order for 1 and 3 mm), angular speed ~200 rad/s, while aggregates/dendrites meander at **2–4 Hz** with small noisy tilts [S9][S15]. In the cleanest lab experiment, heavy sub-mm spheroids in air **overshoot and oscillate** about their stable orientation (inertia-driven) rather than settling monotonically as they do in water [S29].

**Why it matters.** A field of constant-alpha, constant-shape sprites is the single strongest "fake snow" signal. **My own synthesis (not a measured result reported by any paper I read): the single visual cue that best separates real snow footage from fake snow is orientation-dependent shape/brightness flicker.** Real flakes collapse to a line and dim when edge-on, open up and glint when face-on; the data behind that cue are the broad measured tilt distributions (13–40°, §2.2), the measured tumbling/meander rates (2–36 Hz), and the strong aspect-ratio spread (0.60–0.85) [S20][S9][S15]. Everything else (wind, depth blur, speed) can be approximately right and the eye will still read it as "particle system" without this. The second cue is speed/depth: real near flakes are fast and blurred; uniform slow sprites read as fake even if they tumble.

**Recipe.** Give every plate-like particle a 3D normal via a tumble angle θ and a tumble-axis heading ψ (see §2.6): `n = (sinψ sinθ, −cosψ sinθ, cosθ)`. Sprite is squashed along the perpendicular to the tumble axis by `|cosθ|`; brightness = ambient + diffuse·max(0,n·L); back face (cosθ<0) gets a tint; crystals/confetti add a specular glint ∝ (n·h)^p. Drive fall speed and lateral drift from the same angles (for a horizontal tumble axis: **face-on to camera = plate vertical = slicing = fast fall; edge-on to camera = plate horizontal = broadside = slow fall**; sideways glide ∝ n_x n_y plus rotational lift ∝ sign(ω)). Recipe detail in §2.6.

**Effect / effort / risk.** Biggest realism-per-line-of-code change after fixing time scale. Effort: medium (add θ, ω, ψ, a transform per sprite). Risk: too-fast tumbling aliases; clamp visual rotation rate or slow it with the global time factor. Sources: [S20][S9][S29][S5][S6][S15].

---

### 3. A compact quasi-steady falling-plate model with published coefficients already exists — use it
**What.** Andersen–Pesavento–Wang (2005) give a 6-state ODE model (x, y, θ, vx′, vy′, ω) with 6 dimensionless coefficients; they fit them from experiment and validated them at Re≈10³ [S6][S7]. Li–Goodwill–Wang–Ristroph (2022) modernised it with explicit angle-of-attack maps for `C_L(α)`, `C_D(α)` and centre of pressure and validated over **Re = 10²–10⁴, h/ℓ = 10⁻³–10⁻¹** [S11]; Pomerenk & Ristroph reproduce the whole model and all constants [S12]. State, equations and constants are in §2.1.

**Why it matters.** This single model gives steady descent, fluttering, tumbling, mixed/chaotic regimes and the correct flutter→tumble transition from physical parameters (thickness ratio β, dimensionless inertia I*, Re). It is ~six ODEs and a handful of transcendentals per step: affordable for a few hundred near/large particles, too expensive for 6000 far particles (use LOD, §2.6).

**Recipe / scalings.**
- Dimensionless variables: length ℓ (plate length), velocity `U=√((ρ_s/ρ_f−1) g h)` (h=thickness; U is also the Belmonte/Tinklenberg velocity scale), `I*=(π/64)(ρ_s/ρ_f)/(D/h)` for a disc, `Re=Uℓ/ν`.
- In the small-β limit (β=h/ℓ≪1): `I* v̇x′ = (I*+1)ω vy′ − Γ vy′ − sinθ − Fxν`; `(I*+1) v̇y′ = −I*ω vx′ + Γ vx′ − cosθ − Fyν`; `(¼I*+1/12) ω̇ = −vx′ vy′ − τν`, with `Γ=(2/π)(−C_T vx′vy′/|v| + C_R ω)`, `Fν=(1/π)(A−B(vx′²−vy′²)/|v|²)|v|(vx′,vy′)`, `τν=(μ1+μ2|ω|)ω`. Fitted constants: **C_T=1.2, C_R=π, A=1.4, B=1.0, μ1=μ2=0.2** [S7].
- Flutter/tumble transition in that model at **I*_c≈1.2191** (β≪1, μ=0.2); the period diverges logarithmically: **T = T0 + (2/λ_u) ln(1/|I*−I*_c|)**, with **λ_u=0.3813, T0=4.3629** [S7]. For other coefficient sets/Re the threshold moves; do not treat 1.22 as universal.
- Belmonte et al. measured strips and got a clean analytic law: with `Fr = √(ρ_s h/(ρ_f L))` (equals t_pendulum/t_fall; from their definitions), **sin θ_max = (1.50±0.03) Fr**, transition at **Fr_c=0.67±0.05**, and mean fall speed **U/U0 = (1.25±0.09)Fr + (0.45±0.04)** where **U0=√((ρ_s/ρ_f−1) g h)** [S2][derived from S2 definitions]. Their measured quadratic drag coefficients: A⊥=4.1±0.1, A∥=0.88±0.03 (perpendicular/parallel to strip), rotational A_ω=0.0674.
- Frequency scales: flutter is a **pendulum** time scale, `t_p = √(L/(g(1−ρ_f/ρ_s))) ≈ √(L/g)`, so **f_flutter = C·(1/2π)√(g/L)** with C=O(1–3) (derived from Belmonte's nondimensionalisation [S2]); the alternative Strouhal view is **f = St·U/L** with measured tumbling St=**0.03–0.06** for heavy disks in air (and ~0.1–0.4 in water experiments) [S9]. Tumbling frequency is instead set by inertia: **f_t ≈ O(1)·√(g/(ρ̃ h))**, with measured **f_t τ_t ≈ 1** where **τ_t=√(ρ̃ h/g)=76 ms** for 50 µm PET discs in air, giving **~36 Hz** independent of disc diameter [S9]. Mahadevan's cards: **Ω ≈ √((ρ_s/ρ_f−1) g d)/w** rad/s (d = card thickness, w = width), fit Ω∝d^0.56 w^−1.06; measured 15 Hz for a 75×15×0.1 mm card, descent angle 36°±3° [S4].

**Effect / effort / risk.** This is the most physically defensible route for petals, leaves, confetti and cards. Effort: medium for the stripped 2D version; high if you implement every torque/added-mass term. Risk: model validity is Re≈10²–10⁴, coefficients assume thin rigid plates; petals/leaves are flexible/curved; chaotic regime is genuinely unpredictable (use as visual randomness). For 6000 particles use it only for near particles, with the cheap model below for the rest.

---

### 4. Snow is a mixture with weak size dependence and a wide speed spread — encode the mixture, not a size–speed curve
**What.** Field data (3D tracking of >10⁶ trajectories across eight deployments, Dec 2021–Apr 2023) by snow type [S15]:

| type | mean D | density | still-air W0 | measured Ws | meander f_h / f_z | St=fD/W |
|---|---|---|---|---|---|---|
| aggregate | 0.96±0.63 mm | ~90 kg/m³ | 1.04±0.31 m/s | 1.37±0.22 m/s | 2.6 / 3.8 Hz | 2×10⁻³ |
| graupel | 0.75±0.28 mm | ~220 kg/m³ | 1.03±0.34 m/s | 1.06±0.25 m/s | 5.6 / 6.6 Hz | 4×10⁻³ |
| dendrite | 0.93±0.66 mm | ~280 kg/m³ | 1.01±0.60 m/s | 1.14±0.24 m/s | 2.0 / 3.3 Hz | 2×10⁻³ |
| needle | 0.74±0.34 mm | ~360 kg/m³ | 1.40±0.66 m/s | 1.45±0.17 m/s | 2.5 / 4.1 Hz | 1×10⁻³ |

A separate 35,687-particle camera dataset gives mean fallspeeds of **0.90 m/s for graupel** and **0.72 m/s for aggregates**, with >50% of both distributions below 0.5 m/s; in high turbulence the graupel median fell from **0.68 to 0.33 m/s**, the spread broadened, and the size–speed correlation vanished (r≈−0.05); warmer graupel is denser and faster (1.16 vs 0.70 m/s) [S19]. Plate crystals (0.5–3 mm) fall 0.5–2 m/s with ±0.3–0.7 m/s scatter at fixed size, mostly flat or tumbling at <20° drift [S9]. 1–3 mm PET discs fell **1.14, 1.23, 1.79 m/s** with tumbling frequencies ~36 Hz [S9]. Japanese measurements of rimed flakes: fall speed rises with riming; densely rimed flakes fit **V=198 D^0.23 cm/s** (D in cm), drag coefficients 0.4–1.3 over Re 300–2500, and the dominant fall attitude was an **inverted cone** (heavy side down) [S31]; fall speed also depends strongly on the dominant crystal type, not just melted diameter [S30].

**Why it matters.** Fake snow usually has `speed ∝ size` and one particle type. Real snow has a huge speed distribution at every size, large fluffy aggregates at ~1 m/s (not faster than small crystals by much), fast needles/graupel, and a long tail of low speeds in turbulence. Size–speed correlation is weak; visual variety comes from density/shape/turbulence, not size.

**Recipe.** Per snow type use the terminal-speed relations below, add ±30–50% lognormal scatter in density/area (or directly in speed), and sample size from an exponential/gamma distribution. For visual variety use 70% small crystals/dots (0.3–1.5 mm), 20% medium aggregates (1.5–3 mm), 10% large aggregates (3–8 mm, rare >10 mm) with proportionally reduced number density; make big aggregates low-density and slow-ish, needles/graupel a bit faster and smaller. Sources [S15][S19][S31][S30][S9][S24].

**Terminal speed formulas to implement (no per-particle iteration needed):**
- Locatelli & Hobbs 1974, as used by Li et al. 2024 (D in mm, V in m/s): unrimed radiating aggregate **V=0.8 D^0.16**; conical graupel **V=1.2 D^0.65**; rimed dendrite **V=0.62 D^0.33**; rimed column **V=1.1 L^0.56** [S15].
- Li et al. 2024 re-fits with the same exponents: **aggregates 1.45 D^0.16**, **graupel 1.2 D^0.65**, **dendrites 0.92 D^0.33**, **needles 1.66 L^0.56** (include turbulence; D mm, V m/s) [S15]. Example: 5 mm aggregate → 1.45×5^0.16 = **1.87 m/s** (turbulence-enhanced fit) or 0.8×5^0.16 = **1.04 m/s** (still-air fit); both are inside the plausible 1–2 m/s band. Use 1.0–1.6 m/s as the centre for a 5 mm aggregate.
- General drag/Best-number closure (Böhm 1989 as used by Li 2024): with particle volume Vp, density ρp, effective area Ae, circumscribed area A, air density ρa, viscosity μ, `X = C_D Re² = 8 ρp Vp g ρa/(π μ²) · (A/Ae)^{1/4}`; `C_D = C0(1+δ0/√Re)²` with C0=0.6, δ0=5.83; `C_De = (A/Ae)^{3/4} C_D`; `Re = (δ0²/4)[(1 + (4√X)/(δ0² C0^{1/2}))^{1/2} − 1]²`; then `W0 = Re·μ/(ρa D)` [S15][S26]. Heymsfield & Westbrook 2010 added the area-ratio correction and improved aggregates/dendrites, which the previous methods overestimated [S15][S27]. This is a closed algebraic calculation, good for generating type-consistent speeds offline or at spawn.

**Size distributions.**
- Exponential model `N(D)=N0 exp(−ΛD)` with D in mm, N0 in m⁻³ mm⁻¹ (melted-diameter convention), R in mm h⁻¹ of water equivalent: Gunn & Marshall 1958: **N0=3.8×10³ R^−0.87**, **Λ=2.55 R^−0.48**; Sekhon & Srivastava 1970: **N0=2.5×10³ R^−0.94**, **Λ=2.29 R^−0.45** (from the tabulation in Zhang et al. 2013, converted from cm units) [S24]. Original G&M is a scanned PDF I could not text-extract [S25]; use the tabulation.
- MASC data: normalized spectra are gamma-like; exponential tail slopes **0.60–0.69 mm⁻¹ for aggregates to 1.96–1.99 mm⁻¹ for graupel** [S20][S19], i.e. graupel spectra are steeper (fewer large ones), aggregates flatter.
- For a screen overlay this means: exponentially more tiny flakes than big ones, with big aggregates as rare accents. Do not use a uniform size distribution.

---

### 5. Petals and leaves: measured numbers, the myth, and the Japanese sources
**What.**
- **The 5 cm/s claim is false.** MONOist had a fluid-dynamics PhD test it: an ellipse 20×30×0.5 mm, density 300 kg/m³, C_D=1.2 gives terminal velocity **1.4 m/s** by hand; CFD free fall averaged **1.8 m/s**; conclusion **~2 m/s**, "5 cm/s never happens" (only with a 1.75 m/s updraft) [S36]. The Japanese note essay traces the myth to the anime and says the director reportedly took it from a message, not a measurement [S37].
- **Petals measured:** rose petals (Rosa damascena, 7–14 cm², 49–122 mg) had terminal velocity **1.257–1.572 m/s** in an air column (mean ~1.35–1.46), drag coefficient 0.29–0.79, bulk density 0.014–0.022 g/mL [S38]. Cherry petals are smaller/lighter (roughly 5–20 mg, ~0.8–1.5 cm², ~0.1 mm thick): flat-plate scaling gives **0.9–1.3 m/s** [derived], consistent with MONOist's 1.4–1.8 m/s for the larger model and with the rose data. So use **~1–1.6 m/s** for cherry petals, not cm/s.
- **Tumble/flutter rate:** no direct cherry-petal measurement found. Two independent scalings agree to ~10–20 Hz for a 10–12 mm petal: inertia scaling `f_t≈√(g/(ρ̃ h))` (12–17 Hz for h=0.05–0.1 mm, ρ=800, with the measured prefactor ≈2.7 for discs would be higher) [S9][derived], and kinematic tumbling `f≈V/(2πL)` (13 Hz for V=1 m/s, L=12 mm) [S4][derived]. The pendulum flutter frequency is lower, `(1/2π)√(g/L)` ≈ **4.5 Hz** for 12 mm, times O(1–2), so visible flutter is roughly **4–10 Hz** with fast spin bursts. Hobby petals animations use 0.2–1.3 rev/s (60–480°/s) [S51], which is 10–40× slower than physical tumbling — fine as stylisation, but it is not physics.
- **Drift/sway:** petals/cards glide sideways while tumbling. Tumbling cards drift at ~36° from vertical (lateral ≈0.73×vertical) [S4]; flakes/petals with less lift drift at smaller angles. For petals in still air use lateral excursions of order **one petal width per half-cycle** (amplitude 0.5–1.5 cm ⇒ ~8–24 px at 2 m) and lateral speeds ~0.2–0.4× fall speed; wind dominates. The Namigaeshi paper models individual petal trajectories with a 3D normal turned toward the velocity and separate drag coefficients along normal/tangent [S32], and the Boids paper uses Boids forces to control a group of petals interactively [S33].
- **Leaves:** no direct measurement opened here; from the same flat-plate scaling, a 5–15 cm leaf (areal mass ~0.05–0.15 kg/m²) has **V~0.6–1.5 m/s**, I*≈0.04–0.1 ⇒ flutter regime [derived]. Pendulum flutter frequency `(1/2π)√(g/L)` = **1.4 Hz for 8 cm, 1.0 Hz for 15 cm**, times O(1–2), i.e. **1–3 Hz**; large leaves sway with amplitudes of several cm and flutter/drift laterally, while dry curled leaves tumble faster. Use 1–3 Hz flutter, 2–5 Hz tumble bursts for broad leaves.
- **Japanese CG/tradition:** Namigaeshi (1993) is the exact "falling cherry petals" paper: it controls petal fall with a half-physical model, 432 petals forming a character, 286 frames in ~12 s on a SPARCstation 2 (~42 ms/frame) [S32]. Its model is in §2.3. Later Japanese work: Boids for interactive groups of falling cherry blossoms [S33], normal random walk approximations for cherry blossoms/autumn leaves/snow in mixed reality [S34], and a 2008 CG snowfall paper with a simplified snowflake fall model plus collision/accumulation [S35]. Hobbyist Japanese parameters are in Zenn/note code: petals fall 0.5–1 unit/s with ±0.3 sideways and up to 30 Euler-units/s spin [S49]; Unity leaves use 0.75–1.5 units/s down, 0.35 noise strength at 0.35 Hz, and 60–480°/s main flip [S51].

**Why it matters.** If the app supports petal images, using the same 30–80 px/s snow speeds makes them look like drifting dust; using 1–1.6 m/s plus 4–20 Hz tumble and wind drift makes them read as petals. The Namigaeshi model is an unusually good fit for a cheap per-particle petal model (dozens of flops, controllable).

---

### 6. What to take from the computer-graphics literature (and what not to)
**What.** The CG papers fall into three groups, none of which is a ready-made per-particle 2D ODE for 6000 particles:

| approach | works | cost / fit for this app |
|---|---|---|
| Wejchert & Haumann 1991: mass–spring leaves + analytic wind fields (uniform/source/sink/vortex), normal vs tangential drag with different weights, normal force ≫ tangential [S39] | hundreds of flexible leaves in a designed wind field | **Not per-particle ODE**; mesh/springs far too heavy for 6000; useful idea = attitude-dependent normal/tangential drag and analytic wind primitives |
| Reissell & Pai 2001: learned ARX (autoregressive exogenous) stochastic models for a candle flame and falling leaf [S48][snippet] | interactive stochastic motion | needs training data; not per-particle; useful only as an offline way to learn a 2-state filter |
| Xie & Miyata 2012/2014: Re–I* phase diagram → 6 primitive motions → precomputed trajectory database + motion graph + Markov chain; wind by log profile + 1/f^β noise [S41][S42] | realistic single-object paths with interactive control | too heavy/memory-hungry at 1000s (Li et al. report ~3 ms/frame for one leaf [S43]); its **ODEs** (Eq. 4, lift/drag) and phase-diagram taxonomy are useful; not suitable per particle |
| Li et al. 2015: GPU version of Xie–Miyata; leaf path as 15-D feature (5 stages × {primitive, duration, start}), 6 primitive motions, GPU reconstruction, angular ODE `dω/dt=−k_aω−(3πρV²/l)cos(α+θ)sin(α+θ)` [S43] | tens of thousands of leaves on GPU | GPU compute shader not available to iced canvas; motion-synthesis look is good; suggests LOD/parametric trajectories rather than full physics |
| Vázquez & Balsa 2007/2008: precomputed path textures (up to 200 samples of position + rotation), per-leaf random reuse, vertex shader [S44] | thousands of leaves | rendering trick for GPU; in 2D CPU you would still need per-particle state; confirms shared-path reuse and pseudo-random perturbation looks acceptable |
| Desbenoit et al. 2006: template trajectories for fluttering/rolling/tumbling + leaf stacking [S45] | autumn scenes | same conclusion: templates are adequate |
| Wei et al. 2003 "Blowing in the Wind": lattice Boltzmann flow around feathers/leaves [S43, related work] | accurate wake physics | far too expensive (LBM; as cited [S43]) |
| Martin et al. 2015 OmniAD: data-driven 3D drag/lift from wind-tunnel/CFD training, real-time per-object model [S47][snippet] | arbitrary 3D objects, interactive design | offline acquisition/ML; not a small analytic formula, overkill for 2D flakes |
| Umetani et al. 2014 Pteromys: compact data-driven glider aerodynamics + wing-shape optimisation [S47] | flying glider design | gliders, not falling plates; not applicable per particle |

**Simplest thing that looks right.** A per-particle **procedural attitude** (θ,ω,ψ) + **anisotropic drag/terminal-speed function of θ** + **lateral glide from tilt and spin** + **meander at measured frequencies** + **one flat sprite with foreshortening/brightness/backface/glint**. That is exactly the model family of the Japanese 1993 Namigaeshi paper, the hobby Unity/Zenn implementations, and a stripped Li/Andersen plate model. It costs ~20–60 flops per particle per step and has no memory/database overhead. Adding the full quasi-steady ODE for the nearest ~100 particles is the next step if you want physical fluttering/tumbling transitions.

---

### 7. Turbulence: a shared, correlated wind field plus a depth-scaled response matters more than any single-particle sine
**What.** Field measurements show snow settling in turbulence is not a sum of independent per-flake oscillations [S16][S17]:
- Snow particles preferentially concentrate on the **downward side of vortices**; 78% of prograde vortices showed faster settling on the downward side, average settling difference 0.56⟨w⟩; particles in clusters fall faster than the mean, clusters are vertically elongated, fractal, power-law sized (area PDF exponent ≈ −2) and can reach integral scales [S16][S17].
- At near-critical Stokes number (St=τp/τη≈0.1–1), settling enhancement can be **multi-fold** (≈7× in one field campaign, versus ~3× in earlier work) [S16]; in 3D weak-turbulence field data, the enhancement was moderate (**up to 32% for aggregates**, 13% dendrites, 4% needles, 3% graupel) [S15].
- For **plate crystals**, homogeneous turbulence **reduced** terminal velocity by up to **35%** (largest discs most affected; drag nonlinearity from lateral excursions), progressively eliminated flat-falling and made tumbling prevalent, while rotation rates stayed similar to still air [S10]. This is opposite in sign to lab water experiments — density ratio matters.
- Acceleration PDFs of snow in the surface layer have wide exponential tails consistent with St≈0.1–0.4 and still-air terminal velocities smaller than measured fall speeds [S18]. Singh et al. 2023 report the acceleration distribution is exponential with a "universal" scaling independent of turbulence/flake type, with low-density fluffy flakes most responsive [S28].
- Orientation fluctuations: orientation of heavy spheroids in air decays **oscillatorily** (inertia-driven, large density ratio), unlike monotonic alignment in water; tilt timescales overlap atmospheric turbulence timescales (Kolmogorov times 0.04–0.4 s), and the model shows a bifurcation from oscillatory to monotonic decay [S29]. In turbulence, orientation spread increases: tilt median 28°→40°, mode 13°→23° from low to high turbulence [S20].

**Why it matters.** Two practical consequences:
1. **Wind must be shared and spatially coherent** across particles (the app already has gusts + turbulence, but x/y value-noise is not divergence-free and its screen-space scales are probably much too large/slow for real snow; for 2 m/s wind over 2 m scale, eddies at 10–50 Hz are negligible visually, but 1–5 Hz gusts at 0.2–1 m scales matter). Use curl noise or a sum of a few travelling Fourier modes with a Kolmogorov-like k^-5/3 spectrum (the CG wind literature uses 1/f^β noise; β=5/3) [S41][S46]. Add per-flake response time (Stokes-like lag) so small/heavy particles follow the wind less.
2. **Turbulence broadening of fall speed and orientation** should be visible as correlated bursts/clusters, not white noise. A simple visual approximation: multiply the shared gust field's effect on orientation and horizontal speed; let fast regions have more tilted/tumbling flakes and slower broadside phases.

**Recipe.** Keep a shared wind field `W(x,y,t)` (sum of 2–3 low-frequency travelling modes + gust events + a curl-noise eddy field). Each particle has a relaxation time τ_i (≈ V_t/g × factor; 0.05–0.2 s for aggregates, 0.03–0.1 s for petals/leaves); `v ← v + (W + v_fall(θ) − v) (1−e^{−dt/τ_i})`. Add orientation forcing proportional to |W−v| and local vorticity so turbulent patches produce more tumbling; add a small random torque with variance ∝ turbulence intensity. Cluster the wind field in space so flakes bunch on downdrafts (visual clustering: lower opacity/size spread where concentration is high) rather than independent sines.

---

### 8. One flat sprite can sell 3D tumbling: foreshortening + facing brightness + backface + spin-coupled drift
**What.** With a single sprite, the 3D attitude is conveyed by four cheap cues acting together [S9][S15][S20][S6][S11]:
1. **Foreshortening:** squash the sprite perpendicular to the projected tumble axis by `|cosθ|` (or `max(|cosθ|, 0.12)` to avoid sub-pixel vanishing). Minimum width is a thin bright line, not zero.
2. **Brightness by facing angle:** fake diffuse lighting `I = I_amb + I_dif·max(0, n·L)` with a fixed light vector (e.g. from upper-left/front). For opaque objects, do not also multiply alpha by |cosθ| if you already squashed the sprite (that double-counts area). For translucent petals/crystals, opacity can increase edge-on (longer optical path): α = 1−(1−α0)^{1/max(|nz|,0.2)}.
3. **Back face tint:** when `nz<0`, multiply RGB by a backface tint (for cherry petals: paler/whiter underside; for leaves: lighter matte underside; for confetti: different colour/foil). Flip or mirror the sprite when needed.
4. **Attitude–glide coupling:** the same θ,ω that foreshorten the sprite must drive fall speed and lateral drift. Vertical drag peaks when the plate is broadside to the flow (n_y large, plate horizontal, seen edge-on as a line); vertical speed peaks when the plate is edge-on to the flow (n_y≈0, plate vertical, seen face-on as a full sprite). Lateral speed has a tilt term ∝ n_x n_y and a **rotational-lift** term whose sign follows ω (persistent one-sided drift while tumbling; oscillating drift while fluttering). This correlation (shape flicker ↔ speed pulses ↔ sideways glide) is what makes tumbling read as physical rather than a sprite doing a random spin.

**Recipe.** See §2.6. Add glints for crystals/confetti: `glint = k_s·max(0,n·h)^p` with h=normalize(L+view), p=20–60; gives brief bright flashes when a face catches the light, which is the "sparkle" seen in real snow video and missing from constant-alpha snow.

**Effect / effort / risk.** Very high payoff. Effort: small (per-sprite transform + per-particle shading/tint). Risks: aliasing of high tumble rates at 60 fps; for 4 px sprites the squash must be antialiased or it will shimmer; shading must not make flakes disappear on white backgrounds (keep ambient floor; test on light and dark backgrounds).

---

### 9. Performance: use two LODs and avoid per-particle trig where possible
**What / cost.**
- Cheap model (attitude phase from a precomputed sine table or analytic phase, anisotropy lookup, relaxation) is ~20–40 flops/particle/step + 1–2 trig ops. At 6000 particles × 60 fps = 360k updates/s the arithmetic is small; the cost is dominated by trig and cache misses. Expect a few ms/frame at 6000 on a laptop core (rough estimate; no benchmark run here), far below rendering.
- Full quasi-steady plate ODE (Li 2022 with atan2, tanh, sqrt, sin/cos, ~6 states) is maybe 200–400 flops + 4–6 transcendentals/step ⇒ 10–30× the cheap model; use for nearest/large particles (say 50–200) only, or as an optional "physical mode".
- Evidence that expensive per-object CG doesn't scale: Li et al. 2015 report that Xie & Miyata's motion-graph approach takes ~3 ms/frame to update a *single* leaf [S43]; the 1993 Namigaeshi half-physical model simulated 432 petals × 286 frames in ~12 s on a SPARCstation 2 = **~42 ms/frame for 432 petals** on 1993 hardware [S32]; the 2008 Japanese CG snow paper explicitly simplified the flake fall model "for practical computation cost" [S35]. Modern scalar CPU can do far more, but 6000 full ODEs with transcendentals is the wrong default for an all-day overlay.
- Memory for cheap model: x,y,vx,vy (or θ,ω), θ, ω, ψ, phase, size, type, opacity ≈ 10 floats = 40 bytes/particle; 6000 = 240 KB. Fine.

**Recipe.** LOD by projected size or depth: nearest 10–15% get full attitude-and-glide ODE + glint/backface; rest get phase-based cheap tumbling with table lookup; far ones (<~2 px) get a moving dot with one sine and no rotation. Share wind evaluation across a grid or sample the field at particle position with cheap value noise (already done).

---

## 2. Details

### 2.1 Free fall of plates, disks and cards

#### Regime map (dimensionless numbers)
- **Disc:** `I* = I/(ρ_f D^5) = (π/64)(ρ_s/ρ_f)/(D/h) = (π/64)ρ̃ h/D`; `Re = V_t D/ν` (Tinklenberg's VtD/ν; Field uses U d/ν); thickness ratio `χ=D/h`. Field et al. map regimes in (Re, I*): steady falling at low Re, periodic fluttering at higher Re and low I*, chaotic at intermediate I*, continuous tumbling at large I*; transition boundaries crisp; t/d negligible for thin disks; they reduce the dynamics to a 1-D map of the tilt angle at each turning point, with a discontinuity at the periodic→chaotic crossover (type-V intermittency) [S1][S9].
- Field's I* formula for a disc: `I* = I_disk/(ρ_f d^5) = π ρ t/(64 ρ_f d)` [S1]. Field's experiments: steel/lead discs d=5.1–18 mm, t=0.076–1.63 mm in water/glycerol, plus paper discs in air [S1].
- **Auguste, Magnaudet & Fabre:** numerically varied density and thickness independently; regime map in (I*, Ar) where `Ar=(3/32) Ug D/ν`, `Ug=√(2|ρ̃−1|gh)` (so Ga=UgD/ν differs by a prefactor); they found thickness/aspect ratio changes the route to non-vertical paths and the boundaries, and identified non-planar regimes with slow precession of the trajectory plane [S9 summary; original paper not accessible, only its abstract].
- **Andersen 2005** adds thickness-to-width β, I*=ρ_s b/(ρ_f a) (a half-major, b half-minor), Re=aU/ν, and finds a wide transition region where cards flutter then tumble once per cycle; the period diverges at the heteroclinic flutter→tumble bifurcation [S7].
- **Tinklenberg 2023** (millimetre discs in air, the closest lab match to atmospheric plates): 1, 2, 3 mm dia × 50 µm PET (ρ_d=1380 kg/m³, I*=2.22, 1.40, 0.93; Re=96, 165, 360). Bimodal: flat/non-tumbling or tumbling; 1 and 3 mm are bimodal, virtually all 2 mm discs tumble; lateral drift angles <20°; tumbling angular speed ~200 rad/s; tumbling frequency ~36 Hz with St=0.03–0.06. They challenge the "Re<100 stays horizontal" folklore. Terminal velocities and drag: see table below [S9].
- **Tinklenberg 2024**: homogeneous turbulence reduces disc terminal velocity up to 35% and destroys flat-falling; tumbling remains with similar rotation rate [S10].

**Measured discs in air (S9 Table 3):**

| D | Vt (m/s) | Re | C_D | X=C_D Re² |
|---|---|---|---|---|
| 1 mm | 1.14±0.17 | 96.2 | 0.86 | 7998 |
| 2 mm | 1.23±0.31 | 165.0 | 0.74 | 20234 |
| 3 mm | 1.79±0.44 | 360.1 | 0.35 | 45526 |

**Other measured scale data.** Card 75×15×0.1 mm, density 1.34 g/cm³, 15 Hz tumbling, descent angle 36°±3°, Re~10² [S4]. Strips in water/glycerol: 1–32 cm long, 1–7 g; Fr from 0.02–1.0; transition Fr_c=0.67±0.05 [S2]. Parallelogram cards (aspect ratio 4) in air: coupled tumbling + autogyration (helical), cone angle ~55° insensitive to parameters, tumbling ~16 Hz (one order of magnitude faster than azimuthal gyration), lift dominated by translation–rotation coupling and only weakly dependent on angle of attack; torque has a large component perpendicular to the card [S8].

#### ODE models (what to actually implement)

**(A) Andersen/Pesavento/Wang 6-state model, small-β limit** (transcribed from S7 eqs 4.7–4.9, 5.1–5.3). State: x,y,θ,vx′,vy′,ω; primes = body frame. Time nondimensionalised by a/U with a half-chord, U=√((ρ_s/ρ_f−1) g b), b half-thickness; parameters I*=ρ_s b/(ρ_f a), β=b/a, Re=aU/ν. In the small-β limit:

```
I* vx'̇ = (I*+1) ω vy' − Γ vy' − sinθ − Fxν
(I*+1) vy'̇ = −I* ω vx' + Γ vx' − cosθ − Fyν
(¼ I* + 1/12) ω̇ = − vx' vy' − τν
```
with, for |v|=√(vx'²+vy'²) (S7 eqs 4.7–4.9):
```
Γ  = (2/π)( −CT vx'vy'/|v| + CR ω )
Fν = (1/π)( A − B (vx'²−vy'²)/(vx'²+vy'²) ) |v| (vx', vy')
τν = (μ1 + μ2|ω|) ω
```
Constants used by those authors: **C_T=1.2, C_R=π, A=1.4, B=1.0, μ1=μ2=0.2** [S7]. With these, I*=1.1 gives periodic flutter, I*=1.4 tumbling, 1.45 period-2 tumbling, 1.6 mixed, 2.2 chaotic (λ_max=0.13), 3.0 small broadside flutter [S7]. At β≪1, μ1=μ2=0.2: **I*_c≈1.2191**, λ_u=0.3813, T0=4.3629; `T=T0+(2/λ_u)ln(1/|I*−I*_c|)` [S7]. (The paper also derives a Hopf boundary for the broadside fixed point, §6.1, which separates steady broadside descent from oscillatory motion.)

**(B) Li et al. 2022 quasi-steady model** (S11, reproduced in S12). Dimensional equations above in my summary; key coefficients (Re≈10²–10⁴):
```
f(α) = [1 − tanh((α−α0)/δ)]/2,  α0=14°, δ=6°
C_L(α) = f·C_L1 sinα + (1−f)·C_L2 sin(2α)          C_L1=5.2, C_L2=0.95
C_D(α) = f·(C_D0 + C_D1 sin²α) + (1−f)·C_D(π/2) sin²α   C_D0=0.1, C_D1=5.0, C_D(π/2)=1.9
C_P(α)/ℓ = f·(C_P0 − C_P1 α²) + (1−f)·C_P2(1−α/(π/2))  C_P0=0.3, C_P1=3.5, C_P2=0.2
C_R = 1.1,  ℓ_RL = 0
```
with `L_T=½ρ_fℓ C_L(α)|v_cv|(v_y,−v_x)`, `L_R=−½ρ_fℓ² C_R ω(v_y,−v_x)`, `D=−½ρ_fℓ C_D(α)|v_cv|(v_x,v_y)`, `v_cv=(vx′,vy′−ωℓ_CM)`, `α=atan((vy′−ωℓ_CM)/vx′)`, added masses `m11=0, m22=πρ_fℓ²/4, I_a=πρ_fℓ⁴[1+8(2ℓ_CM/ℓ)²]/128`; torques `τ_T`, `τ_RL`, `τ_RD`, `τ_B` as in S12 eq 4.3. The lift/drag curves show a stall drop at α≈15°; rotational lift dominates tumbling (≈75% of total lift in Pesavento & Wang's Navier–Stokes case at Re=1100, I=0.17, aspect ratio 0.125 [S5]).
- Validated flight modes vs centre-of-mass position: tumbling, fluttering, progressive fluttering, bounding, gliding, diving [S11]. Good for cards/petals/leaves if you need physical mode selection.

**(C) Belmonte 1998 scaling model** (simpler, analytic, quasi-2D strips) [S2]:
- `U0=√(M′g/(ρ_f w L)) = √((ρ_s/ρ_f−1) g h)`, `t_y=L/U0`, `t_p=√(M L/(M′g))`, `Fr=t_p/t_y=√(M/(ρ_f w L²))=√(ρ_s h/(ρ_f L))`.
- Measured: `sinθ_max=(1.50±0.03)Fr`; `U/U0=(1.25±0.09)Fr+(0.45±0.04)`; `Fr_c=0.67±0.05` [S2].
- Forces: quadratic drag parallel/perp to strip `F∥=2A∥ρ w L V²`, `F⊥=2A⊥ρ w L V²`, A⊥=4.1±0.1, A∥=0.88±0.03; rotational drag `F_ω=2A_ωρ w L⁴ω²`, A_ω=0.0674; lift from Kutta–Joukowski (proportional to |sinφ|); the ODEs are nondimensionalised by U0 and tp and depend on Fr only [S2].
- This model was modified from Tanabe–Kaneko (1994), whose simpler 2D model with lift and friction already produced five regimes—periodic rotation, chaotic rotation, chaotic fluttering, periodic fluttering, simple perpendicular fall—as friction increases [S3][S2]. Tanabe–Kaneko's original equations are not accessible to me (paywalled); the abstract-level description is all I can verify [S3].

**(D) Varshney et al. 2013 (3D)** [S8]: parallelograms show coupled tumbling + autogyration; cone angle ~55°, tumbling ~16 Hz, azimuthal one order slower; lift is dominated by translation–rotation coupling and weakly dependent on angle of attack; torque has a large normal component due to the tumbling axis not coinciding with a principal axis. For a 3D petal/card, adding a slowly precessing tumble-axis heading ψ (helical precession) reproduces the look with two angles.

*Naming note:* I could not identify separate papers matching "Lee et al. on fluttering disks" or "Varshney et al. hovering" with the available search routes. The closest verified works are Varshney et al. 2013 on coupled tumbling–helical parallelograms [S8] and Zhong, Chen & Lee's thin-disk experiments on the transition from planar zigzag to spiral (summarised in [S13]); I did not read the latter directly.

#### Flutter/tumble frequency & amplitude summary

| quantity | formula / scaling | evidence |
|---|---|---|
| flutter amplitude (tilt) | `sin θ_max = 1.50 Fr`, Fr=√(ρ_s h/(ρ_f L)) | measured strips, Fr<0.67 [S2] |
| flutter frequency | `f ≈ C/(2π)√(g/L)` (pendulum time `t_p≈√(L/g)`) | from Belmonte's time scale [S2]; C=O(1–3) [derived] |
| alternative frequency | `f = St·U/L`; St≈0.1–0.4 (water discs), 0.03–0.06 (air discs tumbling) | [S9] summary of Auguste; Tinklenberg measurements |
| lateral amplitude (flutter) | order `L sinθ_max`; lateral speed ~`U sinθ_max` | [S2][derived] |
| tumbling frequency (thin plate) | `f_t ≈ O(1)√(g/(ρ̃ h))`; measured `f_t τ_t ≈ 1`, τ_t=√(ρ̃ h/g)=76 ms for 50 µm PET; 36 Hz for 1–3 mm discs | [S9] |
| tumbling frequency (card) | `Ω ≈ √((ρ_s/ρ_f−1) g d)/w` rad/s (fit Ω∝d^0.56 w^−1.06) | 15 Hz for 75×15×0.1 mm card; descent 36°±3° [S4] |
| descent speed (strips) | `U/U0 = 1.25 Fr + 0.45` | [S2] |
| period near transition | `T = T0 + (2/λ_u) ln(1/|I*−I*_c|)`, T0=4.3629, λ_u=0.3813 | [S7] |
| transition thresholds | Belmonte Fr_c=0.67±0.05; Andersen I*_c=1.2191 (their model); experiments: I*≈0.2–0.4 for flutter→tumble; Re≈100 threshold folklore disputed | [S2][S7][S9][S13] |

*Note on thresholds:* different papers define I* differently (disc vs strip vs 2D ellipse). Tinklenberg notes Belmonte's Fr=0.67 corresponds to I*≈0.4 in the common disc convention; Andersen's ODE gives I*_c=1.22 with its coefficients; direct Navier–Stokes and viscosity experiments find the transition near I*≈0.2–0.4 for some thickness ratios [S13][S9]. Use thresholds only as a coarse classifier; for petals (I*≈0.1–0.4 depending on density/thickness) expect **both** flutter and tumble in the same burst population [derived].

---

### 2.2 Snow: terminal velocity, size distributions, orientation, turbulence

#### Terminal velocity: measured ranges
- Plate crystals: 0.5 to >2 m/s, ±0.3–0.7 m/s spread at fixed size (Kajikawa; Barthazy & Schefold, as cited in S9) [S9]. A 5-year in-situ dataset (0.06–3.2 mm) found overall 0.06–1.6 m/s; medians: plates 0.39, graupel 0.57, needles 0.34 m/s (their data are dominated by small cloud crystals; binning improves correlations) [S21].
- Barthazy & Schefold's HVSD measurements (2,342 needles, 1,495 plates, 1,232 dendrites, 768 graupel) found an exponential fit `v(D)=a0(1−e^{−a1D})` describes the size–fall-speed relation better than a power law across wide size ranges; 50% of unrimed dendrites differ more than 0.22 m/s from the median in their size class [S22][S23].
- Aggregates/graupel/dendrites/needles means from S15 table (see top findings). Graupel average 0.90 m/s, aggregates 0.72 m/s in S19 (larger camera dataset); >50% of each under 0.5 m/s.
- Dense Japanese measurements: densely rimed snowflakes **V=198 D^0.23 cm/s** (D in cm); drag coefficients 0.4–1.3 for Re 300–2500, slightly decreasing with Re; inverted-cone attitude common [S31]. Snowflake fall speed depends strongly on the dominant crystal type and not only on melted diameter; power laws V=kD^n are not always the best fit per crystal type [S30].
- Terminal speed rises with riming because density/compactness grows [S31][S19]; warm-temperature graupel denser and faster [S19].
- Use the four Locatelli–Hobbs laws [S15] for a quick generator; for a 5 mm aggregate it gives only ~1.0–1.9 m/s, whereas a 2 mm plate crystal gives ~1.2 m/s (Tinklenberg: 2 mm plate 1.23 m/s) and a 3 mm plate 1.79 m/s. So crystal speed ≈ roughly independent of size over 1–3 mm but jumps for thicker/larger plates; aggregate speed is weakly size-dependent (exponent 0.16).

#### Size distributions
- Exponential: `N(D)=N0e^{−ΛD}` (D in mm): G&M 1958 N0=3.8e3 R^−0.87, Λ=2.55 R^−0.48; S&S 1970 N0=2.5e3 R^−0.94, Λ=2.29 R^−0.45 (R mm/h water equivalent) [S24]. Gamma-like in MASC data with exponential tail slopes 0.60–0.69 mm⁻¹ (aggregates) to 1.96–1.99 mm⁻¹ (graupel) [S19][S20].
- Visual consequence: exponentially many small, few large. A realistic screenshot has mostly tiny dots/crystals and a few large soft aggregates; the big ones are not uniformly scaled copies of small ones (they are irregular, lower-density, slower relative to their size than a naive V∝√D would predict).

#### Orientation, fall attitude, swinging
- 72,966 MASC flakes: median tilt of the major dimension from horizontal 35° graupel, 35° rimed, 39° aggregates; modes 20°, 16°, 13°; median aspect ratio 0.60 aggregate, 0.70 moderately rimed, 0.85 graupel; fall-speed mode ~1 m/s for all [S20].
- Turbulence broadens tilt: low turbulence (E<0.4 m²/s²) mode 13°, median 28°; high (E>3.8) mode 23°, median 40°; orientation weakly related to size and riming, strongly to turbulence [S20].
- Plate crystals in air: non-tumbling discs stay near horizontal; tumbling ones rotate through all orientations; at the same time lateral drift <20° [S9]. In turbulence, flat orientation disappears and tumbling dominates, but rotation rates similar [S10].
- D-A-CH (D-ICI) data: most crystals fall horizontally; vertically oriented particles fall faster on average (0.42 vs 0.34 m/s median) [S21]. Rimed flakes in Japan mostly adopt an inverted-cone attitude with the heavy side down [S31].
- Heavy spheroids in air: inertia-driven decaying tilt oscillations; important for sub-mm crystals/ash [S29].
- "Swinging": fluttering aggregates/dendrites meander sinusoidally with acceleration peaks 2.6/3.8 Hz (aggregate), 2.0/3.3 Hz (dendrite); graupel faster 5.6/6.6 Hz; needles 2.5/4.1 Hz; measured horizontal accel magnitude 0.27/0.30/0.19/0.22 m/s² and vertical 0.60/0.47/0.45/0.55 m/s² for agg/dend/graupel/needle [S15]. For a sinusoidal component `a`, displacement amplitude `A=a/(2πf)²`: e.g. aggregate horizontal 0.27 m/s² at 2.6 Hz → **A≈1.0 mm**; vertical 0.60 at 3.8 Hz → **1.05 mm** [derived]. So the fast jitter is about one body diameter; larger wander comes from turbulence/wind (u′≈0.16 m/s) [S15].

#### Turbulence and clustering
- Nemes 2017: field campaign Re_λ=940; acceleration PDFs consistent with St=0.1–0.4; still-air terminal velocities estimated from St are much smaller than measured fall speeds → settling enhancement by turbulence [S18].
- Li 2021: SLPIV + PTV; near-critical St; settling enhancement around **7×** on average; snow concentrated on downward side of vortices; 78% prograde vortices have faster downward-side settling (mean difference 0.56⟨w⟩); ⟨w⟩=0.73 m/s; particle horizontal/vertical acceleration conditioned on vortex sides up to −0.16 to −0.33 m/s² [S16].
- Li 2021 (JFM 912): three snow events; clustering first observed in natural flow; clusters power-law area distribution ~−2, fractal, vertically elongated, fall speed increases with cluster size; when Sv>1 crossing-trajectories gives strong accelerations [S17].
- Li 2024 (3D weak turbulence): enhancement up to 32% aggregates, 13% dendrites, 4% needles, 3% graupel; St≈0.44–0.87; meander frequencies are much lower than vortex shedding of disks, giving St~10⁻³; graupel's 5.6 Hz matches 1/τ_η≈4.6 Hz; horizontal acceleration less than vertical [S15].
- Tinklenberg 2024 (discs in air): turbulence **reduces** terminal velocity up to 35% (opposite sign to water), kills flat-falling, tumbling prevalent, rotation rate unchanged; attributed to nonlinear drag + lateral excursions [S10].
- Singh 2023: universal exponential scaling of Lagrangian snowflake accelerations in turbulence, insensitive to snowflake type/turbulence; fluffy low-density flakes most responsive [S28].
- Orientation oscillations from inertia: heavy spheroids in air oscillate in tilt and decay; the paper compares these tilt timescales to Kolmogorov times of 0.04–0.4 s; in turbulence this broadens orientation variance; relevant to crystals and ash [S29].

**The single visual cue separating real snow footage from fake snow (my interpretation of the data).** It is **orientation-dependent flicker**: real flakes continually change projected shape and brightness as they tumble (broad tilt distribution 13–40°, aspect ratios 0.60–0.85, plate tumbling up to ~36 Hz, aggregates meandering/wobbling at 2–6 Hz, crystals glinting when a face catches light), while naive fake snow is a field of constant-silhouette, constant-alpha sprites that only translate. Supporting measured facts: orientation is broad and changes with turbulence [S20], plates tumble at tens of Hz [S9], aggregates/dendrites have 2–6 Hz orientation/meander fluctuations [S15]. The second-order cue is lack of motion blur/speed–depth consistency (35 px/frame at 2 m for a real 5 mm aggregate at 60 fps). I did not find a paper that states this "single cue" directly; it is an inference.

**Practical snow wind recipe.** Shared wind field (not per-flake independent). Use 2D curl noise or a handful of travelling waves with temporal frequencies 0.2–2 Hz and spatial wavelengths ~0.3–2 m at the 2 m reference plane; amplitude ~0.1–0.3 m/s light air, with gusts 1–3 m/s; add 3D-ish per-flake horizontal wobble at 2–6 Hz with amplitude 1–6 px at 2 m (derived from S15) and vertical speed modulation ±10–20% at twice that frequency; vary orientation/tumble more inside high-wind regions (gust coupling). Do not make every flake's sway identical or independent white noise; use spatially correlated phases (clusters/gust fronts).

---

### 2.3 Petals, leaves and Japanese sources in detail

#### The 5 cm/s myth and real petal speeds
- MONOist (Japanese, 2015, by a fluid-engineering PhD): petal modeled as ellipse 20×30×0.5 mm, density 300 kg/m³, S=471 mm², C_D=1.2: `v=√(2mg/(ρ C_D S))=1.4 m/s`; CFD free-fall average **1.8 m/s**; "actual is about 2 m/s"; 5 cm/s only if a 1.75 m/s updraft; also notes wet snow (牡丹雪) falls 0.3–0.8 m/s and petals scatter 1–2 m around the tree base because crosswind is comparable to fall speed [S36].
- Japanese note essay references MONOist and questions the myth; notes the anime director got the number from a message, not measurement [S37].
- Rose petals measured in an air column: terminal velocity **1.257–1.572 m/s** across harvest times/dates; mass 0.049–0.122 g; projected area 7.1–13.8 cm²; C_D 0.287–0.790; density 0.014–0.022 g/mL (bulk) [S38]. 
- Cherry petal estimate [derived]: typical cherry petal mass ~5–20 mg, area 0.8–1.5 cm², thickness ~0.05–0.15 mm, effective density ~300–800 kg/m³ → flat-plate terminal speed 0.9–1.3 m/s; add tilt/tumble → ~1.0–1.4 m/s. So both Japanese and Turkish measurements agree: **~1 m/s, not 0.05 m/s**.

#### Petal/leaf kinematics numbers to animate
- Turning/translation scales: for a 12 mm cherry petal, `f_tumble≈V/(2πL)` = 13 Hz at 1 m/s (L=12 mm); inertia scale `√(g/(ρ̃h))` = 12–17 Hz for h=0.05–0.1 mm, ρ=800; with the Tinklenberg measured prefactor (36 Hz vs 1/τ=13 Hz, factor ~2.7) the upper estimate is 30–45 Hz. Use 8–20 Hz spin, with a lower-frequency flutter envelope 3–8 Hz (`(1/2π)√(g/L)=4.5 Hz` for 12 mm, times O(1–2)).
- Petal I*: for D=12 mm, h=0.1 mm, ρ_s=800 kg/m³: I*=(π/64)(800/1.2)/(120)=**0.27** — right in the mixed flutter/tumble zone [derived from S9 formula/S2 relation]. So a petal population should contain both flutterers and tumblers; not all identical.
- Drift: cards drift ~0.73× vertical (36° angle) when tumbling with high lift [S4]; petals are lighter with less lift; use lateral drift 0.1–0.4× fall speed plus wind. Flutter lateral amplitude ~0.5–1.5 petal length; period 1/flutter.
- Leaves: `t_p≈√(L/g)`: 8 cm → 0.09 s → 1.76 Hz; 15 cm → 0.124 s → 1.29 Hz; so flutter 1–3 Hz, amplitude ~0.5–1 L; tumble leaves (dry, curled) 2–5 Hz; terminal speed 0.6–1.5 m/s; I*≈0.04–0.1 (flutter) [derived]. The descent is mostly broadside-ish with side-to-side gliding, not continuous end-over-end tumbling; some species autorotate (maple, not modelled here).

#### Japanese CG and hobby sources

**Namigaeshi (1993), the key paper** [S32]. "CGソフト「なみかへし」に関する表現技術 : 花びらの落下運動の制御", 原瀬裕孝・室田秀樹, テレビジョン学会技術報告 17(24), 7–12. Full text read (Japanese, scanned PDF with OCR quirks, formulas legible). Model:
- Over one step T, positional update: `L = V_s T + ½ V_g T` (Eq. 1/6).
- The increment from acceleration `V_i=A T` is decomposed relative to the current surface normal `N`: `V_p=(V_i·N)N` (Eq. 3), `V_h=V_i−V_p` (Eq. 4), `V_g=H·V_h + P·V_p` (Eq. 5), with **H > P > 0** ("virtual air resistance" coefficients; different weights along the surface and normal).
- Rotation: angular rate `ω_g = angle(N,V_g) × g_ratio` (Eq. 7), direction rotates N toward V_g. Rotation is also added from initial spin; wind sources (`point`, `spot`, `uniform`, `vortex`) apply velocity and rotation similarly (`ω_w = angle(N,V_w) × k_ratio`), with exponential falloff in time/distance (Eqs. 9–12).
- Keyframe blending: each frame the simulated position `P_s` is pulled toward a keyframed target `P_k` by `S=(P_k−P_s)·s_ratio` with `s_ratio` ramping from 0 to 1 (Eq. 13, Fig. 6); this gives interactive directional control while keeping physical-looking motion.
- Production use: 432 cherry petals arranged as a character shape; 8 of them keyframed; point and cylindrical wind sources; step 1/30 s; 286 frames took ~12 s on a SPARCstation 2; scene shows petals blown and fluttering [S32].
- Why useful: it is a **petal-specific half-physical model** requiring only a normal vector, velocity decomposition (2 dot products), one angle, and one rotation; it directly couples attitude to velocity and wind. For our 2D app we can use its 2D slice: `u_eff = H·u_t + P·u_n`, with H≫P; rot rate toward `u_eff` by `g_ratio·angle`. (In the paper, Eq. 5 weights tangential motion by H and normal by P with H>P>0; this makes edge-on motion easier than broadside motion, i.e. plates slice through air, which generates tumbling when combined with the normal-toward-velocity rotation.)

**Other Japanese sources:**
- Boids 桜落花 (2016): says falling petals/leaves are strongly air-resistance-affected and irregular; previous physics simulation was slow and hard to control; uses Boids to make petal-group motion lightweight and interactively controllable/editable [S33 abstract].
- MR natural falling objects (2005): cherry blossoms, autumn leaves, snow approximated by **normal random walk** for fluttering natural objects; adaptable to wind changes and CPU load for various polygon sizes [S34 abstract].
- CG snowfall (2008): complex snowflake shapes and wind make trajectories complex; proposes a simplified snowflake fall motion model for practical cost, multi-depth-map collision detection, and a simple snow accumulation model [S35 abstract].
- Snowflake motion analysis (1991/2002) and related papers exist on J-STAGE (falling snowflake trajectory analysis via sequential images) [S52]; I did not read them, they are a lead only.
- Hobby parameters: Zenn "花びら的なものが落ちてくる" (2023): petals fall at 0.5–1.0 units/s (random), sideways ±0.3, X/Z random; rotation speed `rand³×30` (Euler-angle units/s) added to Euler angles, Y = ¼×, Z = ½×; respawn at top [S49]. Unity note "落ち葉" (2026): Start Speed 0, Gravity 0, Velocity over Lifetime Y = −0.75…−1.5 units/s, X = 0.35; Noise separate axes strength X=0.35, frequency 0.35, scroll 0.15, octaves 1, damping on; Rotation over Lifetime X −30…30°/s, Y 60…480°/s, Z −25…25°/s; Start Rotation 0–360° [S51]. These are the "looks nice" values from practice; compare to physics: leaves flip ~0.2–1.3 rev/s here vs real ~10–20 Hz tumbling for small plates; for large leaves 1–3 Hz is actually close, so the hobby value works for leaves, not for petals/small cards.
- Zenn hsylife three.js article: focuses on transparent depthWrite, InstancedMesh, quaternion vs Euler, avoiding per-frame object allocation; no physics numbers [S50].

---

### 2.4 Computer graphics survey (detailed)

- **Wejchert & Haumann 1991** "Animation aerodynamics", SIGGRAPH '91, pp. 19–22: two-part decomposition—fluid flow regime and object behaviour; applied to hundreds of flexible leaves blown by wind [S39 snippet]. The companion GI '91 paper [S40 read] gives the model: particles as masses/springs; wind fields made from analytic primitives—uniform, source, sink, vortex (velocity potentials listed); relative wind `v_i=G_i−V_i`; for triangular surface elements resolve relative wind into normal and tangential components and apply forces with weights `a_n ≫ a_t`; "normally a_n is chosen much larger than a_t because surfaces facing into the wind experience much larger forces than surfaces parallel to the wind." The force equations themselves are images in my PDF and did not extract (quadratic in relative velocity implied); the structure is clear. Leaves were spring-mass meshes with two topologies; observed "floaters", "spinners", etc. [S40]. **Not suitable** for 6000 particles; take the normal/tangential drag weighting and analytic wind primitives.
- **Reissell & Pai 2001**: ARX stochastic models learned for candle flame and falling leaf; interactive stochastic simulation, not a physical particle model [S48 snippet].
- **Xie & Miyata 2012/2014**: phase diagram (Re, I*) → six primitive motions (steady descent, periodic tumbling, transitional chaotic, periodic fluttering, transitional helix, periodic spiral); precomputed trajectory database + trajectory search trees + motion graph + first-order Markov chain; ODE Eq. 4 (lift + drag) used offline; wind from log wind profile + 1/f^β spectrum with β=5/3, amplitudes A_u,A_v,A_w; Li et al. note the single-leaf update cost as ~3 ms/frame [S43]; real-time only via synthesis [S41][S42]. Their angular rotation ODE from Tanabe–Kaneko is reused in Li et al. 2015 [S43].
- **Li, Qian, Tong, Chang, Zhang 2015**: GPU framework; leaf trajectory feature = 5 stages × (primitive motion index, duration, start point); piecewise smooth primitive trajectories (Eq. 1–2, harmonic); angular ODE Eq. 3 `dω/dt = −k_aω − (3πρV²/l) cos(α+θ) sin(α+θ)`; Markov transition table for motion class (Table 1); render/update fully on GPU; designed for massive counts [S43].
- **Vázquez & Balsa 2007/2008**: falling path precomputed from a 3D simulation of a planar object under gravity/wind (up to 200 samples of 3-pos + 3-rot); shared path texture; vertex shader modifies path per leaf (random scaling/rotation/reuse) and handles 7000–13500 leaves at real time with 1M polygons [S44]. Rendering-only; not physics.
- **Desbenoit, Galin, Akkouche, Grosjean 2006**: autumn scene; stochastically detaches leaves, applies template trajectory models (vertical, chaotic, flutter, tumble, spiral), then rigid-body stacking; 7439 leaves; template motion adequate for background [S45].
- **Wei et al. 2003** "Blowing in the Wind": LBM flow for light bodies/feathers; high cost, cannot designate trajectory [S43 related work, read there].
- **Martin et al. 2015 OmniAD**: data-driven omni-directional aerodynamics for 3D rigid objects; real-time model after offline wind-tunnel/CFD acquisition [S47 snippet].
- **Umetani et al. 2014 Pteromys**: compact data-driven glider wing aerodynamics fitted from captured trajectories, interactive shape optimisation [S47 read abstract page]. Not for falling particles.
- **Okabe et al.**: could not identify a falling-leaf/petal paper by this name with the tools available; not verified. Treat as not found rather than guess.

**Synthesis.** For a per-particle 2D side-view overlay, the cheapest good-looking model is not any of these full systems; it is the shared idea behind the 1993 Namigaeshi model and the stripped Li/Andersen ODE: one attitude angle (plus tumble-axis heading), a drag/terminal-speed function of attitude, a lateral glide from tilt and spin, and a shared wind field. Motion graphs (Xie/Li) give variety but need per-particle lookup tables and are overkill; CFD/LBM/OmniAD are offline or GPU-heavy; Vázquez is a rendering technique that still needs trajectories.

---

### 2.5 Screen-space numbers and critique of current defaults

Given 5 mm aggregate ⇒ diameter 8 px at z=2 m:
- Angular/pixel scale at 2 m: `p2 = 8 px / 0.005 m = 1600 px/m`; one radian = `p2·z = 3200 px`; a 5 mm object at 2 m subtends 0.0025 rad = 8 px.
- At depth z: `p(z)=3200/z px/m`. Pixel speed of a physical speed V: `V_px = V·3200/z`. Pixel size of physical length L: `L_px=L·3200/z`. Angular rotation rate stays the same (rad/s); tumble frequency in Hz stays the same with depth.

| object at z=2 m | physical diameter/size | px size | real fall speed | px/s | real f (Hz) | note |
|---|---|---|---|---|---|---|
| 5 mm aggregate | 5 mm | 8 px | 1.0–1.9 m/s | 1600–3040 | 2–4 meander; 1–4 wobble | reference |
| 2 mm plate crystal | 2 mm | 3.2 px | 1.0–1.8 m/s | 1600–2880 | 10–36 tumble | use stylised larger sprite or accept sub-px |
| 12 mm cherry petal | 12 mm | 19 px | 1.0–1.4 m/s | 1600–2240 | 3–8 flutter; 8–20 tumble | 19 px at 2 m |
| 8 cm leaf | 80 mm | 128 px | 0.6–1.5 m/s | 960–2400 | 1–3 flutter | huge near camera |
| 10 mm confetti | 10 mm | 16 px | 0.8–2 m/s | 1280–3200 | 5–20 | |
| 100 µm ash | 0.1 mm | 0.32 px | 0.1–0.5 m/s | 160–800 | 5–20 orientation | effectively subpixel |

At different depths for the 5 mm aggregate (V=1.3 m/s):
- z=1 m: 16 px, 4160 px/s; z=2 m: 8 px, 2080 px/s; z=4 m: 4 px, 1040 px/s; z=8 m: 2 px, 520 px/s.
- So scaling all px speeds and sizes by 2/z is exact for a fixed physical object at different depths.

**Sway numbers for the reference aggregate:**
- Field measured horizontal accel fluctuation 0.27 m/s² at 2.6 Hz and vertical 0.60 m/s² at 3.8 Hz (Table IV, S15). For a sinusoid `a(t)=a_ω sin(2πft)`, displacement amplitude `A=a_ω/(2πf)²`: horizontal 1.0 mm = 1.6 px; vertical 1.05 mm = 1.7 px at 2 m [derived]. This is the fast "quiver".
- Measured flow fluctuation u′≈0.16 m/s [S15]; if a snowflake follows part of it (say 0.03–0.1 m/s lateral velocity), at 2 m that is 48–160 px/s; at 2–4 Hz it gives displacement amplitudes 2–13 px. So typical visible lateral sway: **±2–10 px at 2–4 Hz**, peak sway speed **30–160 px/s**. In stronger wind/turbulence, larger slow excursions.
- Vertical speed modulation: ±10–20% around the mean at twice the wobble frequency (edge-on vs broadside), plus turbulence.
- 5 mm aggregate vs setting: fall 1600–3000 px/s; sway 2–10 px at 2–4 Hz; sway vel 30–160 px/s.

**Current defaults (30–80 px/s, drift 20, sway_rate 0.7–1.9 rad/s = 0.11–0.30 Hz):**
- Fall 30–80 px/s = 1.9–5.0 cm/s at this scale ⇒ **20–80× too slow**; ironically equals the debunked 5 cm/s myth.
- Sway frequency 0.11–0.30 Hz ⇒ **~10–25× too slow** (should be 2–4 Hz; 4–6 Hz for graupel).
- Sway velocity 20 px/s (×0.3–1 random) = 6–20 px/s ⇒ **~3–10× too slow** for the visible fast quiver at 2–10 px amplitude and 2–4 Hz (needs 30–250 px/s peak); but if you keep the slow slow-motion look, 20 px/s at 0.2 Hz gives 16 px amplitude, which is ~2× too wide for the aggregate's fast quiver but fine as slow wind drift.
- Relative sway/fall: current ~0.4; measured u′/W~0.1–0.2 (horizontal velocity fluctuations vs fall speed) ⇒ **2–4× too wide relative to fall**.
- **Recommended fix: pick one time-scale factor `s` and apply it consistently.** Under `s`, all velocities and frequencies scale by s; displacements in px stay unchanged. Reference aggregate (5 mm at 2 m, real numbers: fall 2080 px/s, sway 2.6 Hz, sway displacement 5 px): with `s=0.05`: fall ≈ 104 px/s, sway freq ≈ 0.13 Hz, peak sway velocity = 2π·0.13·5 ≈ 4 px/s, sway amplitude 5 px. With `s=0.1`: fall ≈ 208 px/s, sway freq ≈ 0.26 Hz, sway velocity ≈ 8 px/s. Current defaults (fall 30–80 px/s, sway 20 px/s at 0.2 Hz) are equivalent to s≈0.03 for fall, s≈0.08 for sway frequency, and an amplitude of ~16 px: the fall speed is ~2–3× too slow relative to the sway, and the sway amplitude is ~3× too wide. Choose `s` in 0.03–0.1 for a calm overlay, set fall and sway velocity/frequency from the same `s`, and keep sway amplitude at the physical 2–10 px at the reference plane.
- **Physical mode** (s=1) is the values in the table above; it needs motion blur (at 2080 px/s a 60 fps frame moves 35 px) and will alias at 60 fps without it. Expose it as a toggle rather than the default.

---

### 2.6 Per-particle recipes

#### Common state and update (SoA, 2D screen)
For each particle, store (float unless noted):
`x, y` (px), `vx, vy` (px/s), `z` (depth, m), `L` (physical diameter, m; draw size = `L·p(z)` px), `theta, omega, psi, psi_rate` (attitude), `phase, type`, `life`, `tint` (packed).
Params per particle from type/material: `V_broad` (m/s or px/s), `Cn, Ct` (drag normal/tangent relative, 1..20), `K_glide`, `K_rot`, `omega_ref`, `f_meander`, `A_meander`, `alpha0`, `glint`, `back_tint`.

Pseudo-code per step (after integrating the shared wind at (x,y,t)):
```
// 1. attitude
theta += omega * dt
psi   += psi_rate * dt          // slow precession of tumble axis, optional
n_x = sin(psi)*sin(theta)
n_y = -cos(psi)*sin(theta)
n_z = cos(theta)
// 2. speed from attitude (cheap anisotropic drag)
c_eff = Ct + (Cn - Ct)*n_y*n_y
Vfall = V_broad * sqrt(Cn / c_eff)       // fast when n_y~0 (edge-on to flow), slow when broadside
// 3. lateral target: wind + tilt glide + rotational lift
vx_t = wind_x + K_glide * Vfall * n_x * n_y + K_rot * (omega/omega_ref) * Vfall
vy_t = wind_y + Vfall                     // wind_y is typically ~0, gusts vertical too
// 4. relax velocity (semi-implicit, stable for large dt)
a = 1 - exp(-dt / tau)   // tau ~ V/g for plates (0.05-0.2 s) or per type
vx += (vx_t - vx)*a
vy += (vy_t - vy)*a
x += vx*dt
y += vy*dt
```
For snow aggregates use a cheaper variant: no rigid attitude; `Vfall = Vt*(1 + m_y*sin(2*pi*fz*t + phz))`; `vx_t = wind_x + A_x*sin(2*pi*fh*t + phx)` with 2–4 Hz and amplitude set per type; add shared gust; and a small pseudo-random 3D wobble for sprite scale/brightness.

For flutter/tumble classification per particle (heuristic): compute I* = (π/64)(ρ_s/ρ_air)/(D/h) (disc) or Fr = sqrt(ρ_s h/(ρ_air L)); classify with random draw near the transition: I* < 0.15 pure flutter (oscillate θ around rest with amplitude ~sinθmax=1.5Fr and f=flutter); I* 0.15–0.45 mixed: randomly pick flutter or tumble per burst, occasionally switch; I*>0.45 tumble (ω constant-ish, f_t from V/(2πL) or sqrt(g/(ρ̃ h)), with ω sign random). `V_broad` in the code is the **horizontal broadside terminal speed** (slow end), not the mean tumbling speed: for a tumbling plate the observed mean includes fast vertical-slice phases, so set V_broad ≈ mean/1.5–2. Note that measured heavy discs in air tumble even at I*~0.9–2.2 and even Re=96; use Re and aspect too if you care, otherwise randomise.

#### (a) Snow aggregates
- Physical: D 0.5–8 mm (median ~1–3 mm, exponential tail); ρ_p~90 kg/m³; drag nearly isotropic (Cn/Ct ~1.3–2); terminal speed from L&H aggregate law V=0.8–1.45 D_mm^0.16 m/s (5 mm ⇒ 1.0–1.9 m/s; most ~1 m/s). Fall-speed spread ±30–50%.
- State/animation: large soft irregular sprite; Vfall base plus vertical modulation ±10–20% at 3–5 Hz; horizontal meander 2–4 Hz, amplitude 2–10 px at 2 m (3–6 mm), plus slower wind wander (τ 0.1–0.2 s response to shared wind); attitude wobble: θ = θ0 + 20–45°·sin(2π f_w t) with f_w 1–4 Hz; projected size scale = 0.85+0.15|cosθ| (do NOT collapse to a line; aggregates are not flat plates); brightness = 0.8+0.2|cosθ| + glint 0.05; no backface distinction.
- Sway coupling: when the aggregate tilts away from broadside (n_y smaller, thus more face-on and faster in the plate convention), let Vfall rise slightly; sideways velocity follows the wind (use tilt term K_glide~0.1–0.2).
- Screen at reference: size 8 px for 5 mm; fall 1600–2400 px/s; sway ±2–10 px at 2–4 Hz; brightness flicker ±15% at 2–4 Hz.

#### (b) Snow crystals (plates/dendrites/needles)
- Physical: D 0.2–3 mm, h~10–60 µm; density: plate/dendrite porous 100–900 (dendrite ~280, plates effectively 500–900), needles ~360; terminal speed: 0.3–1.8 m/s (2 mm plate ~1.2 m/s; 2mm dendrite ~1.0–1.1; needle 1.4–1.5 m/s; tiny crystals <0.5mm ~0.1–0.5 m/s [S21]).
- Plate crystal modes: flat stable or tumbling at 10–40 Hz (36 Hz for 2 mm); St 0.03–0.06; angular speed ~200 rad/s; tilt distribution broad (mode 13–23° from horizontal, median 28–40°); turbulence destroys flat mode and reduces fall speed up to 35% for larger plates [S9][S10][S20].
- Dendrites: lower tumble/meander (2–8 Hz), rotate/rock irregularly; needles: align nearly vertical/tumble slowly, fall fastest, smallest frontal area.
- Cheap visual: per-particle `theta` with ω = ±(8–36 Hz)·2π (slow factor applies); squash sprite by max(|cosθ|, 0.12); brightness = ambient + diffuse with strong contrast; glint = ks·(n·h)^p for plates (flash when face-on); backface same colour but slightly lower alpha; opacity edge-on increases if sprite is translucent. Vfall = V_broad·sqrt(Cn/(Ct+(Cn−Ct)n_y²)) with Cn/Ct≈10–20: big speed pulses as it turns (face-on to camera = full hexagon = vertical plate slicing = fast; edge-on to camera = line = horizontal plate broadside = slow). Lateral drift = K_rot sign(ω)·Vfall (K_rot 0.1–0.3) + small K_glide.
- Screen at reference: a 2 mm plate at 2 m is 3.2 px; if your crystal sprites are 4–8 px, they represent larger stylised crystals (1–5 mm), which is acceptable; fall 1600–2800 px/s; flicker 10–36 Hz is faster than the 60 fps frame rate — cap visual ω or use the global slow factor, otherwise aliasing. Plate glints should read as occasional bright flashes.

#### (c) Petals (cherry, rose, generic)
- Physical: cherry 8–15 mm diameter; mass 5–20 mg; areal density ~0.05–0.15 kg/m²; thickness 0.05–0.15 mm; I*≈0.1–0.4 (near transition); terminal speed **1.0–1.6 m/s** (rose measured 1.26–1.57; cherry ~0.9–1.4; MONOist 1.4–1.8 for a thick model). 
- Mixed modes per particle: 40–60% flutter, 40–60% tumble. Flutter: θ oscillates ±(30–70°) with f 3–8 Hz (pendulum scale 4.5 Hz for 12 mm × O(1–2)); lateral amplitude 0.5–1.5L, K_glide 0.3–0.6; tumble: continuous ω = ±2π·(6–18 Hz) with slow variation, K_rot 0.2–0.4, lateral drift 0.1–0.3 Vfall. Visual ω sign random; add ψ (tumble axis heading) random and precessing slowly (0.1–0.5 Hz) to get 3D-looking flips.
- Anisotropy Cn/Ct ~10–20; thin translucent sprite: edge-on gets more opaque/saturated; backface tint paler (for pink petals mix toward white 20–30%); glint subtle.
- Screen at reference (12 mm): 19 px; fall 1600–2240 px/s; tumble 8–18 Hz; flutter 3–8 Hz; amplitude 10–30 px lateral; drift 2–6 px per cycle; at slow factor s, scale speeds/frequencies by s, keep px amplitudes.

#### (d) Leaves
- Physical: 3–15 cm; areal mass ~0.05–0.15 kg/m²; I*≈0.04–0.1 ⇒ mostly flutter, not tumbling; terminal speed 0.6–1.5 m/s; flutter f≈(1/2π)·√(g/L)·(1–2) = 1–3 Hz for 5–15 cm; lateral amplitude ~0.3–1 L; slight rolling around long axis (leaf blade twists), so use θ oscillation ±20–50° with a roll angle φ spinning slowly; some leaves (dry/curled) tumble at 2–5 Hz; gust response strong (large area, low areal density).
- Model: use same attitude update with strong K_glide (0.3–0.6) and low K_rot (0.1–0.2); Cn/Ct 10–20; large inertia τ~0.2–0.4 s so leaves swing slowly; own flutter phase/frequency ~sqrt(g/L); wind gust can trigger transitions to rolling/tumbling (randomly switch mode with probability ∝gust).
- Render: opaque leaf sprite; squash along tumble axis; backface lighter/matte (e.g. +15% brightness, less saturation); diffuse shading + soft glint.
- Screen at reference (8 cm): 128 px, fall 960–2400 px/s, flutter 1.2–2.5 Hz, amplitude 30–80 px. Big leaves near camera will legitimately whoosh by; in a calm overlay use slow factor.

#### (e) Embers / ash
- Physical: volcanic ash 20–500 µm, density 1000–2500 (effective 500–1000 for porous ash), terminal speed 0.05–1 m/s (100 µm ~0.2–0.5 m/s); orientation oscillations from inertia (tilt timescales comparable to Kolmogorov times 0.04–0.4 s), decaying in still air and re-excited in turbulence [S29]; ash in air aligns broadside down on average.
- Embers (burning char/paper flakes) 2–10 mm, low density 50–200 kg/m³, terminal speed 0.3–1.2 m/s; tumble 2–8 Hz; emissive. In an overlay: glowing orange; brightness flicker 5–15 Hz; model as light petal with stronger wobble/updraft response; color cools from yellow-white to red to grey over lifetime; shape shrinks as it burns; wind plus buoyant heat plume (upward velocity near bottom).
- Attitude/glide: petals-like but Cn/Ct ~2–5 (porous), K_rot 0.1–0.2, plus turbulence; backface darker ash grey. Visual: strong flicker in brightness (emission), less need for glint; foreshortening + flicker sell 3D.
- Screen: ash at 0.1 mm is subpixel at 2 m; draw as 1 px specks with slow fall and quick orientation-driven alpha flicker; embers 4–10 px, fall 300–1200 px/s if physical.

#### (f) Confetti
- Physical: paper/foil 5–20 mm, 50–150 µm thick, areal density 60–150 g/m² (ρ~800–1200), I*≈0.15–0.5 (mixed flutter/tumble for paper; metallic film heavier → tumble); terminal speed 0.8–2 m/s; tumbling 5–20 Hz (10 mm at 1.2 m/s ⇒ V/(2πL)=19 Hz); lateral drift strong with spin; glints very strong (metallic/foil).
- Model: same as petal with higher Cn/Ct (15–25), stronger K_rot (0.3–0.5), K_glide 0.2–0.4; ω sign random, spin 2π·(1–4 rev/s × slow factor); ψ random; occasional flutter. Glint `ks·(n·h)^30` with ks up to 1.5 on face-on flashes; backface different colour or duller (foil backside); opacity high; high specular brightness makes flips flash white—very readable at small size.
- Screen: at 10 mm → 16 px at 2 m; fall 1280–3200 px/s; spin 5–20 Hz; drift up to 0.5×fall; use slow factor for calm scenes.

#### Rendering equations (one flat sprite → 3D tumble)
Given θ (tumble angle out of the screen plane), ψ (heading of tumble axis in the screen plane), normal `n=(sinψ sinθ, −cosψ sinθ, cosθ)`:
- **Foreshortening.** Projection of the sprite onto the screen: one in-plane direction (the tumble axis `a=(cosψ,sinψ,0)`) is unchanged; the perpendicular in-plane direction is scaled by `|n_z| = |cosθ|`. Draw the sprite rotated so its local axis lies along a, scaled non-uniformly `(1, max(|cosθ|, ε))` (ε ≈ 0.1–0.15, or 0.5 px / sprite radius). For a 2D canvas without non-uniform transforms, approximate with `uniform scale sqrt(max(|cosθ|,ε))` and `alpha` compensation; but non-uniform transform is much better.
- **Facing brightness.** Light unit vector L (e.g. `(−0.35,−0.5,0.79)`). `lum = amb + diff*max(0, n·L)`; clamp 0.35–1.25. Apply as multiply on sprite RGB (cache 3–4 tone variants if per-image alpha tint is expensive). Intuition: flat face catching overhead light glows, edge-on goes dim/blue.
- **Back face.** If `n_z<0`, use backface tint (multiply RGB by per-type tint, e.g. (1.08,0.98,1.0) for petal underside, (1.1,1.1,1.05) for leaf underside; or darken for shadowed back). Optionally mirror the sprite along its in-plane axis.
- **Glints (crystals, foil confetti).** `spec = ks * pow(max(0, n·h), p)`, `h=normalize(L+(0,0,1))`, p=20–60; add white/slightly blue specular to RGB or add an additive small glow sprite. Because n rotates quickly, scale glow smoothly with |n_z| to avoid aliasing.
- **Translucency (petals/crystals).** Alpha can rise edge-on: `alpha = 1 − (1−alpha0)^(1/max(|n_z|,0.2))` (cap 1). For opaque cards/confetti/leaves do not do this.
- **Anti-aliasing.** At 4 px radius, the squashed dimension can drop below 1 px; use max(ε) and fade alpha as `min(1, |n_z|/ε)` for the last bit, or pre-render a small mip chain; otherwise the sprite will shimmer. This app already suffers MSAA-off seams; a hard 0-width quad will make dark/bright pixel flicker.
- **Do not double-count.** If you squash the sprite by |cosθ|, its covered area is already ∝ |cosθ|; multiplying alpha by |cosθ| as well makes edge-on too faint. If you cannot squash, then scale alpha by |cosθ| instead (a dot fading, not a rotating plate).

#### Attitude–glide coupling summary (why it sells the effect)
- `n_y` large (plate horizontal, broadside to fall): maximum drag ⇒ minimum fall speed; seen from camera it is edge-on (thin line) if the tumble axis is horizontal. That is why a tumbling card **slows and thins** at the top of its rotation and **speeds up and opens** when it slices vertically.
- `n_x n_y` nonzero: pressure drag has a horizontal component ⇒ glide in the direction the plate is tilted; reverses each half-turn.
- ω term with constant sign during tumbling: net rotational lift in one direction (because lift ∝ ω×v) ⇒ persistent one-sided drift; during fluttering ω changes sign every half-cycle ⇒ back-and-forth sway. This is the physical reason cards drift steadily when tumbling and only sway when fluttering [S2][S4][S5][S11]. For our purposes a term `K_rot*(ω/ω_ref)*Vfall` in vx reproduces it in one multiply-add.
- Settling speed also depends on orientation: vertically tilted dendrites/plates fall faster (measured 0.42 vs 0.34 m/s median) [S21]; aggregates' orientation changes enhance settling [S15]; use the c(θ) formula above to capture it.

#### Suggested first implementation (cheap, ~30 flops)
1. Add per-particle `theta, omega, psi, type`; compute n.
2. Replace the current two-sine flutter with: 
   - snow: small wobble term on theta + lateral meander using shared gust + 2–4 Hz sine (not 0.2 Hz);
   - petals/leaves/confetti: harmonic theta with amplitude from I*/Fr, or integrate omega with a cheap torque `omega_dot = -γ omega + (k/V) * ...` (or fixed per-particle omega);
   - fall speed multiplier `sqrt(Cn/(Ct+(Cn−Ct)n_y²))`;
   - lateral target `wind_x + K_glide*Vfall*n_x*n_y + K_rot*(omega/omega_ref)*Vfall`.
3. Render squash along tumble axis + facing brightness + backface tint + optional glint.
4. Expose `time_scale`; set default such that snow is visible and pleasant (e.g. 0.05), while keeping all timescales consistent.

---

## 3. Dead ends and myths

- **"Cherry petals fall at 5 cm/s."** False. MONOist's fluid-dynamics verification: 1.4 m/s hand calc, 1.8 m/s CFD, ~2 m/s actual; only a 1.75 m/s updraft would reduce it to 5 cm/s [S36]. Measured rose petals: 1.26–1.57 m/s [S38]. The Japanese anime essay confirms the number is folklore from the film, not a measurement [S37]. The app's default 30–80 px/s at its own stated scale equals 1.9–5.0 cm/s — it literally animates the myth.
- **"Bigger snowflakes fall faster in proportion to size."** For aggregates the exponent is 0.16 (Locatelli–Hobbs; 5 mm aggregate ~1.0–1.9 m/s vs 1 mm ~0.8–1.2 m/s); in turbulence the size–fall-speed correlation can vanish (r≈−0.05) and the mode shifts to lower speeds [S15][S19]. Use density/type and scatter, not `v∝size`.
- **"A sine sway at 0.1–0.3 Hz is how snow falls."** Field spectra peak at 2–6 Hz (2.6/3.8 Hz aggregates), not 0.2 Hz; the fast acceleration is small-displacement (≈1 mm) and the larger drift is wind/turbulence [S15][S16]. Two independent per-flake sines also lack the spatial correlation that makes real snow look like a field (clusters, gusts) [S16][S17].
- **"Turbulence always speeds snow up."** For heavy plate crystals in air, homogeneous turbulence reduces terminal speed up to 35% and eliminates flat-falling; for aggregates/dendrites field enhancements are modest (+13–32%), while single field campaigns with near-critical Stokes number showed multi-fold enhancement; the sign depends on density ratio and Stokes number [S10][S15][S16].
- **"A round white dot adequately represents snow."** Snow is a mixture: plates/dendrites/needles/graupel/aggregates with densities 90–360 kg/m³ and aspect ratios 0.60–0.85; orientations vary 13–40°; plate crystals tumble at tens of Hz [S15][S20][S9]. A dot loses the tumbling glint and speed spread, which are the visible cues.
- **"Use the Tanabe–Kaneko/Belmonte equations as-is for all leaves."** Their models assume rigid quasi-2D plates in a Hele-Shaw cell / high-Re strip, constant coefficients; they reproduce flutter/tumble qualitatively but give no universal constants for real petals/leaves. Belmonte's Fr_c=0.67 and Andersen's I*_c=1.22 are normalization-dependent; direct Navier–Stokes puts the transition at I*≈0.2–0.3 for some β [S13]. Fine for a single tuned plate, not a universal law.
- **"Motion graphs / precomputed trajectories per particle are cheap."** Xie & Miyata's motion-graph approach needs a trajectory database/tree and ~3 ms to update one leaf [S41][S42][S43]; Li 2015 needed a GPU compute pipeline and reduced each leaf to a 15-D feature to scale [S43]. Vázquez & Balsa's vertex-shader path lookup needs GPU vertex texture fetch and precomputed 3D paths [S44]. None fit a 6000-particle scalar CPU canvas loop.
- **"OmniAD/Pteromys/Wei LBM solve this."** OmniAD acquires aerodynamic coefficients by expensive wind-tunnel/CFD training and targets 3D rigid bodies [S47]; Pteromys learns glider wing aerodynamics for design optimisation [S47]; Wei's LBM is high-cost and can't set a trajectory [S43]. All are offline/overkill for per-particle 2D leaves.
- **"Hobby/FX parameter sets are physical."** The popular Unity leaf effect values (Y velocity −1.5 to −0.75 units/s, Y rotation 60–480°/s) are a few rev/s at most, two orders below real 10–40 Hz tumbling of small plates [S51]. They look fine because they are a slow-motion stylisation; if you use them, slow *all* timescales consistently.
- **"A constant-rate sprite spin is enough."** Without foreshortening and facing brightness, spin in the screen plane reads as a rotating decal; the 3D tell is area collapse + shading + backface + glint [S20][S9][S5].
- **"MASC/snow measurements give one fall-speed curve."** No: same-size fall speeds scatter ±0.3–0.7 m/s for plate crystals [S9], and the MASC distribution is broad with >50% below 0.5 m/s in some datasets [S19]. If your simulation has one speed per size bin it's wrong.

---

## 4. Obscure gems

- **Namigaeshi 1993 half-physical petal model** [S32]: `V_g=H·V_h+P·V_p`, normal turned toward `V_g` by `g_ratio·angle(N,V_g)`; H>P>0; wind primitives and keyframe pull. ~20 flops, directly aimed at falling cherry petals, and it was used to animate 432 petals in 1993. This is probably the single best starting point for petals in a 2D overlay: take its 2D slice with H (tangential) and P (normal) coefficients, add it to a shared wind field, and render with the |cos| attitude cues. The original paper is open access on J-STAGE and the PDF text is readable (Japanese).
- **Belmonte's two measured laws** [S2]: `sin θ_max = 1.50 Fr` and `U/U0 = 1.25 Fr + 0.45`, with `Fr=√(ρ_s h/(ρ_f L))`. These give both flutter amplitude and descent speed from thickness/length without any ODE. Great for per-particle parameter assignment: choose L,h,ρ, compute Fr, set amplitude and base speed.
- **Tinklenberg's f_t τ_t ≈ 1** [S9]: tumbling frequency independent of disc diameter and set by `τ_t=√(ρ̃h/g)` (76 ms → 36 Hz); St=0.03–0.06 for heavy discs in air, much lower than the water-based 0.1–0.4. Also useful: exact I*, Re, Vt table for 1–3 mm discs.
- **Japanese Seppyo 1995 formula** [S31]: `V=198 D^0.23 cm/s` for densely rimed snowflakes; drag coefficients 0.4–1.3 for Re 300–2500; inverted-cone attitude dominates. **Seppyo 1996** [S30]: fall speed strongly depends on the dominant crystal type; V=kD^n is often not the best fit. Useful counterweight to one-size-fits-all snow formulas.
- **Li et al. 2024's per-type table including meander frequencies** [S15] (Table IV): 2.6/3.8 Hz aggregates, 5.6/6.6 Hz graupel, 2.0/3.3 Hz dendrites, 2.5/4.1 Hz needles, with measured horizontal/vertical acceleration amplitudes and St ~1–4×10⁻³. Almost nobody in graphics uses these; they are exactly the numbers a snow simulation needs for sway/tumble.
- **Bhowmick et al. 2023/24 inertia-driven orientation oscillations** [S29]: heavy particles in air overshoot/oscillate in tilt, unlike in water; the harmonic-oscillator criterion and dimensionless groups explain why sub-mm crystals/ash wobble; the timescale overlaps atmospheric turbulence (0.04–0.4 s). This is evidence against simple monotonic wobble and for damped-oscillator attitude.
- **Field et al. long version** [S1] (freely available at umich): full phase diagram description, 1-D return map of tilt at turning points, type-V intermittency, plus the I* formula and regime boundaries.
- **Vázquez-Martín et al. 2021** [S21]: open-access shape-dependent fall speed for 15 crystal shape groups, including orientation dependence (vertical faster than horizontal) and the finding that fall speed correlates better with cross-sectional area than maximum dimension for many shapes. Good if you want crystal-type-specific speeds.
- **Zhang et al. 2013 ACPD Table 2** [S24]: brings G&M 1958 and Sekhon–Srivastava 1970 size-distribution parameters together with unit conversions (cm⁻⁴/cm⁻¹ → m⁻³mm⁻¹); the original 1958 paper is a scanned image.
- **Japanese hobby parameter sets** [S49][S51]: ready-made "looks good in Unity" numbers for petals/leaves (flip 60–480°/s, noise 0.35 @ 0.35 Hz, lateral ±0.3 units/s, Euler spin up to 30 units/s), useful as a sanity check for how much slower stylised FX are than physics.
- **Older Japanese snowflake motion-analysis papers** (J-STAGE titles): 降雪雪片の落下運動解析 (1991), 連続画像を用いた降雪雪片の落下運動解析システム (2002), 複数台ビデオカメラ画像による降雪雪片の落下運動解析 (2005) [snippet via J-STAGE API]. I did not read them (PDF text extraction failed for 2002), but they are a lead for measured snowflake trajectories in Japanese.

---

## 5. Sources

1. **[S1]** Field, Klaus, Moore & Nori 1997, *Chaotic dynamics of falling disks*, Nature 388, 252–254. DOI 10.1038/40817; author long PDF: https://websites.umich.edu/~nori/disks/long.pdf — **[read]** (long PDF) / abstract page https://www.nature.com/articles/40817 [read]. I* formula, phase regimes, 1-D maps, type-V intermittency.
2. **[S2]** Belmonte, Eisenberg & Moses 1998, *From Flutter to Tumble: Inertial Drag and Froude Similarity in Falling Paper*, PRL 81, 345. APS: https://journals.aps.org/prl/abstract/10.1103/PhysRevLett.81.345; full PDF: https://carretero.sdsu.edu/teaching/M-638/lectures/falling_paper1.pdf — **[read]**. Fr definition, Fr_c=0.67±0.05, sinθmax=1.5Fr, U/U0 law, drag coefficients.
3. **[S3]** Tanabe & Kaneko 1994, *Behavior of a Falling Paper*, PRL 73, 1372. https://journals.aps.org/prl/abstract/10.1103/PhysRevLett.73.1372 — **[abstract]**. Lift+friction 2D model; five falling patterns, low-dimensional chaos. Full text paywalled.
4. **[S4]** Mahadevan, Ryu & Samuel 1999, *Tumbling cards*, Phys. Fluids 11, 1–3. PDF: https://softmath.seas.harvard.edu/wp-content/uploads/2019/10/pre2000-05.pdf — **[read]**. Tumbling frequency Ω∼d^0.56w^−1.06, 15 Hz card, 36°±3° descent, kinematic Ω∼V/w.
5. **[S5]** Pesavento & Wang 2004, *Falling Paper: Navier–Stokes Solutions, Model of Fluid Forces, and Center of Mass Elevation*, PRL 93, 144501. PDF: https://dragonfly.tam.cornell.edu/publications/2004_PRL_Pesavento_Wang.pdf — **[read]**. Rotational lift ≈75% of lift, circulation model Γ≈2.6a²ω+0.49a|v|sin2α, I≈Fr².
6. **[S6]** Andersen, Pesavento & Wang 2005a, *Unsteady aerodynamics of fluttering and tumbling plates*, JFM 541, 65–90. PDF: https://dragonfly.tam.cornell.edu/publications/2005_JFM_Andersen_Pesavento_Wang_a.pdf — **[read]**. Circulation/drag/torque models, fitted CT=1.0, CR=1.0–1.4, CD(0)=0.08–0.28, CD(π/2)=2.0 (Table 4).
7. **[S7]** Andersen, Pesavento & Wang 2005b, *Analysis of transitions between fluttering, tumbling and steady descent of falling cards*, JFM 541, 91–104. PDF: https://dragonfly.tam.cornell.edu/publications/2005_JFM_Andersen_Pesavento_Wang_b.pdf — **[read]**. 6-state ODE, CT=1.2, CR=π, A=1.4, B=1.0, μ1=μ2=0.2; I*_c≈1.2191, T divergence, Hopf boundary.
8. **[S8]** Varshney, Chang & Wang 2013, *Unsteady aerodynamic forces and torques on falling parallelograms in coupled tumbling-helical motions*, PRE 87, 053021. APS: https://journals.aps.org/pre/abstract/10.1103/PhysRevE.87.053021; PDF: https://dragonfly.tam.cornell.edu/publications/2013_PRE_Varshney_Chang_Wang.pdf — **[read]**. Cone angle ~55°, tumbling ~16 Hz, rotation–translation lift coupling, weak angle-of-attack dependence.
9. **[S9]** Tinklenberg, Guala & Coletti 2023, *Thin disks falling in air*, JFM 962, A3. DOI: https://doi.org/10.1017/jfm.2023.209; PDF: https://www.cambridge.org/core/services/aop-cambridge-core/content/view/6B469E9BBDE7FD7647FE00A484DC778F/S0022112023002094a.pdf — **[read]**. I*, Re, Vt table, 36 Hz tumble, St=0.03–0.06, f_t τ_t≈1, τ_t=76 ms, regime map and citations of Auguste/Field.
10. **[S10]** Tinklenberg, Guala & Coletti 2024, *Turbulence effect on disk settling dynamics*, JFM 992, A4. DOI: https://doi.org/10.1017/jfm.2024.534 — **[read]**. Turbulence reduces disc terminal speed up to 35%, kills flat-falling, tumbling prevalent, rotation rate unchanged.
11. **[S11]** Li, Goodwill, Wang & Ristroph 2022, *Centre of mass location, flight modes, stability and dynamic modelling of gliders*, JFM 937, A6. DOI: https://doi.org/10.1017/jfm.2022.89 — **[read]**. Quasi-steady model, CL/CD/CP coefficient formulas and constants, modes.
12. **[S12]** Pomerenk & Ristroph 2024, *Aerodynamic equilibria and flight stability of plates at intermediate Reynolds numbers*, arXiv:2408.08864. https://arxiv.org/abs/2408.08864 — **[read]**. Complete Li et al. equations with all constants, rotational-lift torque addition.
13. **[S13]** Loo & Alben 2025, *Falling plates with leading-edge vortex shedding*, arXiv:2503.22606. https://arxiv.org/abs/2503.22606 — **[read]**. Transition ranges I*≈0.2–0.4 from literature, thickness ratio effects, leading-edge shedding.
14. **[S14]** Heisinger, Newton & Kanso 2014, *Coins falling in water*, arXiv:1312.2278. https://arxiv.org/abs/1312.2278 — **[read]**. Coin regime phase diagram and landing statistics (not central to this report).
15. **[S15]** Li, Guala & Hong 2024, *Field investigation of 3D snow settling dynamics under weak atmospheric turbulence*, arXiv:2406.08737. https://arxiv.org/abs/2406.08737 — **[read]**. Four snow types: density, W0, Ws, meander frequencies/accels, St, L&H power laws, Böhm model equations, area ratios.
16. **[S16]** Li, Abraham, Guala & Hong 2021, *Evidence of preferential sweeping during snow settling in atmospheric turbulence*, arXiv:2109.04662 (JFM 928, A8). https://arxiv.org/abs/2109.04662 — **[read]**. 7× settling enhancement, vortex-side preference, 78%/0.56⟨w⟩, conditional accelerations.
17. **[S17]** Li, Lim, Berk, Abraham, Heisel, Guala, Coletti & Hong 2020/2021, *Settling and clustering of snow particles in atmospheric turbulence*, arXiv:2006.09502 (JFM 912, A49). https://arxiv.org/abs/2006.09502 — **[read]**. Natural snow clusters: fractal, vertically elongated, power-law area PDF ≈−2, cluster fall speed increases with size.
18. **[S18]** Nemes, Dasari, Hong, Guala & Coletti 2017, *Snowflakes in the atmospheric surface layer: observation of particle–turbulence dynamics*, JFM 814, 592–613. https://www.cambridge.org/core/journals/journal-of-fluid-mechanics/article/div-classtitlesnowflakes-in-the-atmospheric-surface-layer-observation-of-particleturbulence-dynamicsdiv/FB25E913F649B01A487E527D7B4FE867 — **[abstract]**. Re_λ=940, St≈0.1–0.4, terminal velocities smaller than measured fall speeds.
19. **[S19]** Garrett & Yuter 2014, *Observed influence of riming, temperature, and turbulence on the fallspeed of solid precipitation*, GRL 41, 6515–6522, DOI 10.1002/2014GL061016. PDF: http://www.environmentanalytics.com/pdfs/GarrettYuter_GRL_2014_fallspeedofgraupel.pdf — **[read]**. 35,687 flakes; graupel mean 0.90 vs aggregates 0.72 m/s; >50% <0.5 m/s; turbulence broadens and removes size dependence; warm graupel faster; spectral slopes 0.69–1.99 mm⁻¹.
20. **[S20]** Garrett, Yuter, Fallgatter, Shkurko, Rhodes & Endries 2015, *Orientations and aspect ratios of falling snow*, GRL 42, DOI 10.1002/2015GL064040. PDF: http://www.environmentanalytics.com/pdfs/Garrett_et_al-2015-Geophysical_Research_Letters.pdf — **[read]**. 72,966 flakes; aspect ratios 0.60/0.70/0.85; tilt medians/modes; turbulence broadening; ~1 m/s mode.
21. **[S21]** Vázquez-Martín, Kuhn & Eliasson 2021, *Shape dependence of snow crystal fall speed*, ACP 21, 7545–7565. https://acp.copernicus.org/articles/21/7545/2021/acp-21-7545-2021.pdf — **[read]**. 0.06–3.2 mm, 0.06–1.6 m/s, shape-group medians, vertical vs horizontal speed, area vs size correlations.
22. **[S22]** Barthazy & Schefold (AMS conference paper), *Properties of snowflakes of different riming degree and crystal types*. https://ams.confex.com/ams/pdfpapers/64326.pdf — **[read]**. HVSD instrument, riming degree 0–5 classification, exponential fits; companion to the 2006 Atmos. Res. paper.
23. **[S23]** Schefold, Baschek, Wüest & Barthazy 2002, *Fall velocity and axial ratio of snowflakes*, ERAD. https://iacweb.ethz.ch/doc/publications/schefold_delft_2002.pdf — **[read]**. Fall-speed scatter, axial ratios.
24. **[S24]** Zhang et al. 2013, *Review and uncertainty assessment of size-resolved scavenging...*, ACPD 13, 14823–14869. https://acp.copernicus.org/preprints/13/14823/2013/acpd-13-14823-2013.pdf — **[read]**. Table 2 with Gunn–Marshall and Sekhon–Srivastava parameters in cm units (converted in text).
25. **[S25]** Gunn & Marshall 1958, *The distribution with size of aggregate snowflakes*, J. Meteor. 15, 452–461. Scanned PDF: https://www.atmos.albany.edu/facstaff/rfovell/ATM562/gunn-marshall-1958.pdf — **[snippet]** (downloaded, image-only; parameters taken via [S24]).
26. **[S26]** Böhm 1989, *A general equation for the terminal fall speed of solid hydrometeors*, JAS 46, 2419. DOI: https://doi.org/10.1175/1520-0469(1989)046<2419:AGEFTT>2.0.CO;2 — **[snippet]**; formula and constants read in [S15].
27. **[S27]** Heymsfield & Westbrook 2010, *Advances in the estimation of ice particle fall speeds using laboratory and field measurements*, JAS 67, 2469–2482. https://opensky.ucar.edu/islandora/object/articles%3A17031 — **[snippet/abstract]**; area-ratio correction as described in [S15].
28. **[S28]** Singh, Pardyjak & Garrett 2023, *A universal scaling law for Lagrangian snowflake accelerations in atmospheric turbulence*, Phys. Fluids 35, 123336. EurekAlert: https://www.eurekalert.org/news-releases/1011278 — **[read]**; University of Utah article: https://attheu.utah.edu/facultystaff/the-science-behind-snowflakes/ — **[read]**; AIP page (blocked): https://pubs.aip.org/aip/pof/article/35/12/123336/2930274 — **[snippet]**. Exponential acceleration distribution, universal scaling, fluffy flakes most responsive.
29. **[S29]** Bhowmick et al. 2023/2024, *Inertia induces strong orientation fluctuations of non-spherical atmospheric particles*, arXiv:2303.04299 (PRL 132, 034101). https://arxiv.org/abs/2303.04299 — **[read]**; Physics synopsis: https://physics.aps.org/articles/pdf/10.1103/Physics.17.9 — **[read]**. Inertia-driven oscillatory tilt decay in air, harmonic oscillator model, turbulence-relevant timescales.
30. **[S30]** Kajikawa, Taniguchi & Ito 1996, *雪片の落下速度と構成結晶形との関係* (Relation between snowflake fall speed and constituent crystal types), 雪氷 58(6), 455–462. https://www.jstage.jst.go.jp/article/seppyo1941/58/6/58_6_455/_article/-char/ja/ — **[read]** (text; tables image-only). Fall speed depends strongly on dominant crystal type; V=kD^n often not best; C_D decreases with Re.
31. **[S31]** Ishizaka 1995, *雲粒付雪片の落下速度について* (Fall speed of rimed snowflakes), 雪氷 57(3), 229–238. https://www.jstage.jst.go.jp/article/seppyo1941/57/3/57_3_229/_article/-char/ja/ — **[read]**. Densely rimed V=198D^0.23 cm/s; C_D 0.4–1.3 at Re 300–2500; inverted-cone attitude; density relation σ·d^0.81=0.027.
32. **[S32]** Harase & Murota 1993, *CGソフト「なみかへし」に関する表現技術 : 花びらの落下運動の制御*, テレビジョン学会技術報告 17(24), 7–12, DOI 10.11485/tvtr.17.24_7. https://www.jstage.jst.go.jp/article/tvtr/17/24/17_KJ00001958752/_article/-char/ja/ — **[read]** (full PDF). Half-physical petal model: H/P velocity decomposition, normal rotation toward velocity, wind primitives, keyframe blending; 432 petals, 286 frames/12 s on SPARCstation 2.
33. **[S33]** 2016, *Boids を用いたインタラクティブに操作可能な桜の落花アニメーションの生成手法*, 画像電子学会研究会講演予稿 15.04, 33–36, DOI 10.11371/wiieej.15.04.0_33. https://www.jstage.jst.go.jp/article/wiieej/15.04/0/15.04_33/_article/-char/ja/ — **[abstract]**. Boids for controllable petal-group fall; motivation: physics sims slow/hard to control. Full PDF subscriber-only.
34. **[S34]** 2005, *複合現実型アトラクションのための自然落下物表現法*, 日本バーチャルリアリティ学会論文誌 10(3), 273–, DOI 10.18974/tvrsj.10.3_273. https://www.jstage.jst.go.jp/article/tvrsj/10/3/10_KJ00007498904/_article/-char/ja/ — **[abstract]**. Cherry blossoms/autumn leaves/snow approximated by normal random walk; wind/CPU-load adaptation.
35. **[S35]** 2008, *コンピュータグラフィックスによる降雪表現手法の開発*, 画像電子学会研究会講演予稿 07-05, 179–, DOI 10.11371/wiieej.07-05.0_179. https://www.jstage.jst.go.jp/article/wiieej/07-05/0/07-05_0_179/_article/-char/ja/ — **[abstract]**. Simplified snowflake fall model, multi-depth-map collision, simple accumulation.
36. **[S36]** MONOist 2015-04-01, *桜の花の落ちるスピード「秒速5センチメートル」は正しいのか？：流体力学で検証*. https://monoist.itmedia.co.jp/mn/spv/1504/01/news031.html (pages _2, _3) — **[read]**. 1.4 m/s hand calc, 1.8 m/s CFD, ~2 m/s conclusion, 1.75 m/s updraft condition; wet snow 0.3–0.8 m/s.
37. **[S37]** note, *「秒速5センチメートル」を考え直す* (2026). https://note.com/pure_cobra1903/n/n27e9e4d6aa1a — **[read]**. Cites MONOist; notes anime origin not a measurement.
38. **[S38]** Yilmaz & Ekinci 2011, *Physico-mechanical characteristics of rose petals dealing with the pneumatic harvest of Rosa damascena*, Span. J. Agric. Res. 9(2), 389–394. PDF: https://pdfs.semanticscholar.org/059d/bd10002509650f4619001870475746b8aba1.pdf — **[read]**. Terminal velocity 1.257–1.572 m/s, mass, area, C_D 0.287–0.790, density.
39. **[S39]** Wejchert & Haumann 1991, *Animation aerodynamics*, SIGGRAPH '91, pp. 19–22. https://dl.acm.org/doi/10.1145/122718.122720 — **[snippet]** (ACM page blocked). Companion GI'91 paper [S40] read.
40. **[S40]** Haumann, Wejchert, Arya, Bacon, Khorasani, Norton & Sweeney 1991, *An Application of Motion Design and Control for Physically-Based Animation*, Graphics Interface '91, pp. 279–. https://graphicsinterface.org/wp-content/uploads/gi1991-36.pdf — **[read]**. Wind primitives (uniform/source/sink/vortex), relative wind, normal vs tangential surface forces with a_n≫a_t; mass-spring leaf meshes.
41. **[S41]** Xie & Miyata 2012, *Realistic Motion Simulations of Objects in Free Fall*, CGI 2012. https://www.jaist.ac.jp/~xie/publication/2012-CGI-xie.pdf — **[read]**. Re–I* phase diagram, six primitive motions, trajectory database/tree, Markov motion graph, fBm wind, ODE Eq. 4.
42. **[S42]** Xie & Miyata 2014, *Real-time simulation of lightweight rigid bodies*, The Visual Computer 30, 81–92. https://www.jaist.ac.jp/~xie/publication/2014-TVC-xie.pdf — **[read]**. Extended journal version; same model, synthesis details, performance claims.
43. **[S43]** Li, Qian, Tong, Chang & Zhang 2015, *GPU based real-time simulation of massive falling leaves*, Computational Visual Media 1(4), 351–358. https://www.sciopen.com/local/article_pdf/10.1007/s41095-015-0025-1.pdf — **[read]**. 15-D trajectory feature, six primitive motions, angular ODE Eq. 3, GPU pipeline, Markov transition matrix.
44. **[S44]** Vázquez & Balsa 2007, *Real Time Falling Leaves*, GRAPP. https://upcommons.upc.edu/server/api/core/bitstreams/80fb9693-6566-4ca8-ba25-96ba5559cab1/content — **[read]**. Precomputed path textures (position+rotation), vertex shader, path reuse; 7000–13500 leaves.
45. **[S45]** Desbenoit, Galin, Akkouche & Grosjean 2006, *Modeling Autumn Sceneries*, Eurographics short papers. https://perso.liris.cnrs.fr/egalin/Articles/2006-leaves.pdf — **[read]**. Template trajectories (vertical/chaotic/flutter/tumble/spiral), leaf stacking, 7439 leaves.
46. **[S46]** Khorloo, Gunjee, Sosorbaram & Chiba 2011, *Wind Field Synthesis for Animating Wind-induced Vibration*, IJVR 10(1), 53–60. https://ijvr.eu/article/download/2802/8860 — **[read]**. fBm/1/f^β wind with log wind profile; basis of Xie & Miyata's wind field.
47. **[S47]** Martin, Umetani & Bickel 2015, *OmniAD: Data-driven Omni-directional Aerodynamics*, ACM TOG 34(4). Summary: https://www.physicsbasedanimation.com/2015/07/30/omniad-data-driven-omni-directional-aerodynamics/ — **[snippet]** (page returned 406); Umetani, Koyama, Schmidt & Igarashi 2014, *Pteromys*, project page https://cgenglab.github.io/en/publication/sigg14_pteromys/ — **[read abstract]**. Both are offline/data-driven 3D aerodynamics, not per-particle falling models.
48. **[S48]** Reissell & Pai 2001, *Modeling Stochastic Dynamical Systems for Interactive Simulation*, Computer Graphics Forum. DBLP: https://dblp.org/pid/78/6651.html — **[snippet]**. Learned ARX models for candle flame and falling leaf.
49. **[S49]** Zenn, vins 2023, *花びら的なものが落ちてくる（仮公開）*. https://zenn.dev/vins/articles/fb88adf0f30991 — **[read]**. Hobby petal parameters/code: Y 0.5–1.0 units/s, X/Z ±0.3, Euler spin up to 30 (Euler-angle units/s) with Y/4, Z/2.
50. **[S50]** Zenn, hsylife 2026, *three.jsで花びらが舞う演出を作るときに意識したこと*. https://zenn.dev/hsylife/articles/ecb0e21b508c85 — **[read]**. Implementation notes: transparent/depthWrite, InstancedMesh, quaternion vs Euler, per-frame allocation; no physics numbers.
51. **[S51]** note, ファイブボックス 2026, *【Unity初心者向け】Particle System基礎編⑧｜風に舞う落ち葉を作ろう*. https://note.com/unity_fivebox/n/n8c04c4994e47 — **[read]**. Unity leaf effect parameters: Y −0.75…−1.5 units/s, X 0.35, Noise X 0.35 @ freq 0.35 scroll 0.15, Rotation X −30…30, Y 60…480, Z −25…25 deg/s.
52. **[S52]** (search trail, not independently read) J-STAGE titles found via API for snow/petal queries: 連続画像を用いた降雪雪片の落下運動解析システム (2002), 降雪雪片の落下運動解析 (1991), 複数台ビデオカメラ画像による降雪雪片の落下運動解析 (2005), 桜吹雪の転動 (2015), 落ち葉吹雪の吹き溜まり (2018). URLs via J-STAGE search API `https://api.jstage.jst.go.jp/searchapi/do?service=3&text=...`. **[snippet]** — leads only; not used for numbers.
