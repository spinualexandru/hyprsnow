# 08 — Making Snow (and Petals) Look Real: Shading, Light, Sparkle, Blur

**Topic:** shading and optics for a 2D side-view snow overlay: snow light transport, 1D height-field horizon lighting, micro-detail, glints, falling-flake blur, light-background compositing, sakura petals, dithering and gamma. Every practical recipe is written for this program's stack: a 1D height row of 4 px columns, a few hundred to a few thousand billboard sprites, iced/wgpu + tiny-skia fallback, source-over compositing, MSAA off.

**Colour convention used throughout.** Unless explicitly marked **linear**, all `(r,g,b)` triples and `#RRGGBB` values are **8-bit sRGB-encoded values**, because that is what the layer buffer and the images contain. "Linear" means IEC 61966-2-1 linear light: `c_lin = c_srgb/12.92` for `c_srgb <= 0.04045`, else `((c_srgb+0.055)/1.055)^2.4`; inverse `c_srgb = 12.92 c_lin` for `c_lin <= 0.0031308`, else `1.055 c_lin^(1/2.4) - 0.055` [S14]. All RGB values derived in this report were computed with that transform. Values marked **measured** come from photographs cited in the text; values marked **derived** are calculations done for this report; values marked **art-directed** are starting points to tune by eye. Full source list with URLs is in §5. Sources are tagged **[read]**, **[abstract]** or **[snippet]** as required.

---

## 1. Top findings (ranked)

### F1. Stop shading snow per quad. Use one continuous height-field strip, one global depth coordinate, and per-column horizon lighting computed in O(n).

**What.** The black-line bug and the shading discontinuities have the same root: every 8 px quad currently has its own normal, its own offset top vertices and its own 14 px gradient. Snow light transport is *not* local to a quad. Build one triangle strip per pile with shared top vertices; compute slope, cast shadow, sky visibility and crest convexity **per 4 px column on the CPU** with an exact upper-hull sweep; pass them as vertex attributes. Fragment shader only adds micro-detail, depth tint and sparkle.

**Why it matters here.** It removes the wedge-shaped seams at convex kinks, makes shading continuous across columns, gives physically grounded blue shadows and bright crests, and costs almost nothing: for 1920 px and 4 px columns `n = 480`, two sweeps are `~2n` stack pushes/pops. Per-column horizon shadowing by sweep is exactly the linear-time "largest occluder" idea of Timonen & Westerholm [S10] and Timonen's line-sweep ambient obscurance [S11]: points are inserted incrementally and the horizon query is amortised O(1), independent of occluder radius. Details and tested pseudo-code are in §2.2.

**Recipe (short form).**
- Left horizon at column `i`: `α_L[i] = max_{j<i} atan2(h[j]-h[i], (i-j) dx)`; right horizon mirrored. Compute by maintaining the **upper convex hull** of `(x, h)` in a stack; pop while `cross(last-prev, i-last) >= 0`; the remaining top of stack is the tangent point giving the exact maximum angle. Checked here against brute force on 10,000 random height rows.
- Cosine-weighted 2D sky visibility: `V[i] = clamp(1 - 0.5*(max(0,sin α_L[i]) + max(0,sin α_R[i])), 0, 1)`. Derivation: unobstructed irradiance from a uniform sky in one cross-section is `∫ cos θ dθ`; an occluder at elevation `α` removes `sin α` of the half-hemisphere.
- Directional sun visibility: `elev = atan2(L.y, |L.x|)`; if the light is on the left, `h_side = α_L`, else `α_R`; `sunVis = 1 - smoothstep(elev - w, elev + w, h_side)` with `w ≈ 0.04–0.08 rad` (2–5°) as an art-directed penumbra.
- Crest mask for subsurface glow: `crest[i] = clamp((h[i] - blur(h, σ=8–12 px)[i]) / w_c, 0, 1)`.

**Expected effect.** No gaps at convex kinks; snow reads as one soft body; valleys darken and blue naturally because they lose sky and sun; crests glow; shading no longer jumps at 8 px boundaries. **Effort:** M (replace quad builder with strip + per-column attributes; shader or vertex-gradient shading). **Risks:** the upper-hull stack is exact for the 1D section only; it ignores 3D oblique rays, which is acceptable in a side view. Keep depth tint global (`y_surface(x) - y`), never depth along a local normal. **Sources:** [S10] [abstract], [S11] [abstract], derivation and numerical check here.

---

### F2. Snow is neutral white where sunlit; blue belongs in shadows, valleys and depth.

**What.** Pure snow's visible albedo is extremely high and spectrally almost flat: 96–99 % predicted for pure snow [S2], >0.99 in the blue for clean snow [S7], measured ≈0.99 near 430 nm, still high to 800 nm, falling to 0.45–0.75 at 1000 nm [S3]. Ice is clear; snow looks white because of multiple scattering between many ice–air interfaces [S18]. It looks blue in shadow because the illumination is blue skylight, and it looks bluer with depth because ice absorbs red more than blue [S4][S17].

**Recipe — use these stops (sRGB and linear in §2.1 table).**
- Lit snow: `#F7FAFE` sRGB = `(0.930, 0.956, 0.991)` linear. Never `#FFFFFF` for large bodies; leave a little headroom for glints/highlights.
- Open-sky shadow, soft clear-sky case: `#7BA1DA` sRGB = `(0.198, 0.356, 0.701)` linear. Pure sky-only at the same luminance is `#66A2EE`; the recommended value mixes 30 % neutral snow-to-snow bounce, because real snow shadows are filled by bounce and are less saturated.
- Overcast shadow: `#BEC8D7` sRGB = `(0.515, 0.578, 0.680)` linear (grey-blue, not saturated blue).
- Deep interior (24–40 px below the local top): `#5C88CC` sRGB = `(0.107, 0.246, 0.604)` linear; mix in by depth and valley occlusion, never use it as the whole pile.
- Crest subsurface glow: warm-white `#FFF6EE` in sun (linear `(1.000, 0.922, 0.855)`), cool `#E8F1FF` under overcast, added only on the top 3–5 px of convex crests (`thin = 1 - smoothstep(0, 5 px, depth)`, `sss = 0.25 * crest * thin * (0.3 + 0.7 * sunVis) * glow_col`).

A physically motivated 2D lighting expression:
```
wrap   = saturate((dot(n, L) + 0.35) / 1.35)           // multiple scattering softens terminator
sun_w  = sunVis * wrap
amb_w  = V * (0.55 + 0.45 * n.y)                         // sky on tilted surface (n.y = 1 horizontal)
bounce = 0.18 + 0.25 * (1 - V)                           // snow-to-snow fill, units of sky_lin
amb_w  = max(amb_w, bounce) * (1 - 0.45 * sun_w)
t      = clamp((y_surface - y) / D, 0, 1)                // D = 24–40 px, global depth
col_lin = lit_lin * sun_w
        + mix(sky_lin, deep_lin, 0.25 + 0.45 * t) * amb_w * 0.90
        + sss_col * sss_weight
```
Clamp/tonemap to `[0,1]` before sRGB encoding. For scale: the e-folding (1/e) depth of visible light in most snowpacks is **5–25 cm** (up to ~50 cm in coarse melt-freeze snow) [S4]; 300 px is plausibly ~60 cm of snow, so blue depth should extend tens of px, not stop at 14 px. A 24–40 px visual `D` is a defensible stylisation.

**Why not stronger blue?** Visible snow BRDF is nearly Lambertian up to ~1 µm; the strong forward-scattering peak grows mainly at longer, more absorbing wavelengths or grazing angles [S5]. Directly lit snow should stay near neutral; blue is a shadow/depth cue. **Effort:** S (palette + formula). **Risks:** over-blue lit snow looks like glacier ice; over-saturated shadows on a white document look like a blue sticker (use body alpha 0.86 for shaded snow, §2.6). **Sources:** [S2] [abstract], [S3] [read], [S4] [read], [S5] [read], [S7] [read], [S17] [read], [S18] [read], [S51] [read] for the derived sky calculation.

---

### F3. To be visible on dark *and* light desktops with source-over only, every snow element needs a cool "shadow skirt" plus a near-white core. In premultiplied terms, alpha must exceed the premultiplied colour.

**What.** A white flake or a white pile is invisible on a white document; a grey flake is nearly invisible on a black terminal. Source-over can do **both** lighten and darken if the source is a desaturated cool blue-grey with `rgb_premul < alpha` (it subtracts more backdrop than it adds) while still adding a little light on black. Real snowflakes really do present two ways: bright on a dark background, and as a **transparent/darker silhouette against a bright backlit background** [S49]. Painters have used blue snow shadows since Monet's *The Magpie* [S48].

**Recipe — flake sprite, radial layers (sRGB straight colours, alpha in sRGB-compositing space).**
| radius `r/R` | layer | straight sRGB | alpha | on white (255) | on black (0) |
|---|---|---|---|---|---|
| `0 … 0.55` | core | `#F7FAFE` `(247,250,254)` | 0.90 | `(248,250,254)` (invisible core) | `(222,225,229)` bright |
| `0.55 … 0.72` | cool rim | `#A9C0DE` `(169,192,222)` | 0.78 | `(188,206,229)` blue-grey ring | `(132,150,173)` blue-grey ring |
| `0.72 … 1.00` | shadow skirt, fade to 0 | `#7086A6` `(112,134,166)` | 0.28 → 0 | `(215,221,230)` visible grey-blue halo | `(31,38,46)` subtle dark-blue halo |

Premultiplied 8-bit for the full skirt: `(31, 38, 46, α=71)`; alpha 71 is greater than every premultiplied RGB channel (31, 38, 46). That is the whole trick. On white the three channels drop by 40/34/25 code values; on black they add 31/38/46. WCAG-style contrast is modest (~1.37:1 on both white and black), visible without looking like an outline. Use `R = 1.0–1.5 ×` the flake's physical radius so the skirt is 2–4 px wide, and dither the skirt alpha (§2.8).

**Recipe — pile.**
- Lit body: `#F7FAFE`, alpha 0.96 (opaque enough on dark; nearly invisible on white).
- Shaded body: `#7BA1DA`, alpha 0.86. On white → `(142,174,223)` pastel blue; on black → `(106,138,187)`; visible on both. Deep body `#5C88CC`, alpha 0.88–0.92.
- Silhouette rim: a 1.2–1.5 px feather/skirt of straight `#7086A6` at alpha 0.28–0.32 around the entire visible top edge. On white this is the only thing making a fully-lit pile visible; on dark it reads as a cool edge.
- Contact shadow under the pile base (on the window-top ledge, 5–6 px tall): straight `#606E8A` `(96,110,138)`, alpha 0.32 at the base falling to 0 over 6 px. On white the first row is `(204,209,218)`; on black `(31,35,44)`. Premultiplied 8-bit base `(31,35,44, α=82)`.

**Effort:** S (sprite stops + edge rim/contact quad). **Risks:** skirt too wide or opaque looks like a sticker outline; on pure white the core vanishes and only the ring remains, which is correct and readable. **Sources:** [S12] [read] for source-over, [S49] [read], [S48] [read], arithmetic here using [S14].

---

### F4. Stable snow sparkle = sparse, persistent glint sites with round kernels and smooth temporal envelopes; drive them with slow time + wind + pointer-as-light, never with per-frame pixel noise.

**What.** Real glints are discrete microfacets: in a pixel footprint the expected number reflecting into the eye is `N·D(h)` (facets × NDF at the half-vector), and when that mean is small the count is binomial/Poisson — most pixels have zero, a few have one, rare pixels two, and each lit glint carries full reflected radiance rather than the averaged BRDF [S38] [S37]. That is why glints are few and very bright, and why tiny angle changes switch them on and off. Production snow sparkle does **not** require view motion: Bowles & Wang added an explicit time shift to keep sparkle alive at a stationary viewpoint, ran it independently of lighting (even in shadow/indoors), and made it stable down to 1–2 px by using a round kernel, jittering only the sparkle centre and stepping grid scales logarithmically [S36]. The full shader is in their slide notes.

**Recipe for this overlay (shader grid or ~32–64 persistent particles).** Work in surface-aligned coordinates `(s, d)`: `s` = arc length along the pile top (or `x`), `d` = depth below the surface.
1. **Sites.** Cell size `c = 6–8 px`. `id = floor(p/c)`. Accept a cell as a glint site only if `hash(id) < density`, `density = 0.04–0.07` (about 1 site per 500–1600 px²). Sites are fixed per surface patch; when a pile is rebuilt, keep the same hash seed so unchanged snow does not reshuffle.
2. **Round kernel.** Centre jittered by `±0.25 c` from hash; `q = length(p - centre)`. Radius `r = 0.7–1.4 px`; scale radius up to `r_min = 0.8 px` and multiply amplitude by `(r/r_min)^2` when a smaller glint is requested, so sub-pixel glints lose energy rather than flicker [S36] [S37].
   `k = smoothstep(r, 0, q)` (round, AA); a 1 px white core plus a 2–3 px cool halo (`#F7FAFE` core alpha 1.0; `#7086A6` halo alpha 0.16) keeps glints visible on white as well as dark.
3. **Temporal envelope (no noise per frame).**
   `e(t) = pow(max(0, sin(2π(t/T + phase))), 8)` with `T = 1.2–3.0 s` from hash. FWHM ≈ 0.13 T (≈0.16–0.39 s; half-max when `|sin| = 2^-1/8 ≈ 0.917`), smooth attack/decay, mostly off. Optionally add a fast secondary term `pow(max(0,sin(2π t/T2 + ph2)), 16)` at 8–14 Hz only for the 10 % brightest sites, never for all.
4. **Wind.** `w = clamp(|wind_gust|/wind_max, 0, 1)`; site density and twinkle rate scale with `w` (`T_eff = T / (0.7 + 0.8 w)`), and glints on windward crests get a 1.3–1.6× boost. Wind is the physically plausible cause of changing facet illumination in a still camera.
5. **Pointer as a moving light.** Give each site a fixed random glint normal `G` within ±25–40° of the geometric normal. With `V = (0,1)` (viewer direction in 2D), `Lp = normalize(pointer - pos)`, `H = normalize(Lp + V)`: `align = saturate(dot(G, H))`. Add a specular gate `g_p = smoothstep(0.90, 0.99, align) * (1 - d/Rp)^2`, `Rp = 140–180 px`. Sites light when their fixed mirror orientation happens to reflect the pointer, producing a moving sparkle trail as the pointer sweeps. Do not re-hash positions; only modulate the envelope.
6. **Brightness distribution.** Use a heavy tail: `b = 0.25 + 0.75 * hash^3`; 10 % of sites get a larger 2–3 px halo. Overall `glint = k * e * b * (1 + 1.5 g_p)`. Clamp to 1 in LDR; if the layer can carry HDR/emissive, allow >1 and bloom, otherwise a white 1 px core + halo is enough.

**Why not per-frame noise.** Uniform random brightness per pixel and frame has flat temporal spectrum and reads as TV static; the Bowles & Wang notes criticise exactly this: "we don't want a single sparkle flashing on and off" [S36, slide notes 10]. Persistent sites with slow envelopes give you glints that grow, peak and shrink; the mean count stays low and the motion is smooth at 60 fps.

**Shot noise/statistics check (derived).** If the expected number of lit glints per cell per frame is `λ = density × e(t) × p_align` (e.g. `0.05`), then `P(0)=95.1 %`, `P(1)=4.8 %`, `P(2)=0.12 %` (Poisson). That is the "few, very bright" regime; do not raise density until every cell glints at once.

**Effort:** S–M (fragment hash ~15–20 ALU, or a pool of glint sprites drawn over the pile). **Risks:** density too high → glitter wallpaper; temporal frequency too high → shimmer; pointer gate too tight → sites rarely respond, too loose → whole area lights up. **Sources:** [S36] [read], [S37] [abstract], [S38] [read], [S33] [read] for view/light-dependent glitter, [S39] [snippet], [S40] [snippet], [S52] [snippet].

---

### F5. Falling flakes: draw each flake as a capsule (swept disc) SDF. It unifies motion blur, bokeh and energy conservation; clamp sub-pixel radius and reduce alpha.

**What.** A camera integrates over its shutter time `T_exp`: a moving flake of radius `r0` and speed `v` produces a streak of length `L = v T_exp + 2r0`; the pixel intensity is the time average, so a longer streak is proportionally dimmer [S23, Eq. 15–18; S22, α = 2r0/(vT_exp)]. Out-of-focus flakes become discs of confusion of diameter `c = (f²/N)·|S2−S1| / (S2(S1−f))` on the sensor [S15]; each pixel gets the aperture's shape, usually a round disc, sometimes brighter at the edge ("soap bubble") or centre depending on spherical aberration [S16]. In a 2D overlay we can skip the physical lens and use one per-layer blur radius `R`.

**Unified capsule recipe (derived; traceable to the two conservation laws).**
- Inputs: flake radius `r0` (px), base opacity `α0`, screen velocity `v` (px/s), virtual shutter `T_sh` (default `1/48 s`), bokeh radius `R = max(r0, c/2)` from its depth layer.
- Motion half-length `a = 0.5·|v|·T_sh` (px). Render the set of points within distance `R` of the segment `[p0 - v̂ a, p0 + v̂ a]` — a **capsule**. At `a=0` it is a round bokeh disc; at `R=r0` it is a round-capped streak.
- Area of the capsule: `A = πR² + 4 R a`. Original disc energy proxy: `α0 π r0²`. Conserving energy uniformly over the capsule:
  **`α_capsule = α0 · π r0² / (π R² + 4 R a)`**, clamped to `≤ α0`.
  Checks: `a=0, R=r0` → `α0`; `R=r0, a≫r0` → `α0 π r0/(2L)` (close to Garg & Nayar's thin-streak dimming); `R≫r0` → `α0 (r0/R)²` (bigger blur is dimmer).
- Edge AA (MSAA off): `d = distance(p, segment) - R`; `cov = clamp(0.5 - d, 0, 1)` in pixels; final alpha `α_capsule · cov`.
- Bokeh rim: for `R ≥ 3 px`, multiply the interior by `1 + 0.22·smoothstep(0.6R, 0.93R, r)` and divide alpha by ~1.08 to keep energy; gives a subtle brighter rim without the hard donut of a soap-bubble lens. A uniform disc is also correct [S16].
- Sub-pixel flakes: if `r0 < r_min` (use `r_min = 0.75–1.0 px`), keep `R = r_min`, `a=0` for a dot, and multiply alpha by `(r0/r_min)²`. Never let a moving sub-pixel sprite alternate between 0 and 1 px coverage: that is the flicker source. The flake becomes dim rather than strobing; the dual-tone skirt of F3 keeps the faint dot visible on white.
- LDR caveat: strict energy conservation makes a 4 px flake defocused to `R=10 px` only `(4/10)² = 0.16×` as bright per pixel; at `α0=0.9` → 0.144 alpha, often too faint on white. Use a perceptual exponent for near-layer bokeh: `α = α0·(r0/R)^1.2` (or clamp alpha ≥ 0.10 for near layer) and accept non-physical brightness; the exact formula remains the reference.

**Screen-space numbers from real data.** MASC measurements of natural snowfall (Wasatch Front, Utah): median maximum dimension `Dmax = 1.7 mm` (bracket 1.2–2.4 mm), median equivalent radius `0.65 mm`, aspect ratio median 0.71, fall speed median **0.53 m/s** (bracket 0.18–1.03 m/s) [S24]. Most large flakes are irregular aggregates rather than symmetric six-armed dendrites [S25]. So: use 6-armed crystals rarely (only as small near/mid sprites), make most sprites irregular soft blobs/aggregates with varied opacity; map 1.7 mm to ~3–4 px mid-layer and ~7–10 px near-layer.

**Practical layer table (1080p; art-directed from the physics).**
| layer | share | sprite radius `r0` | speed | bokeh radius `R` | base alpha `α0` | behavior |
|---|---|---|---|---|---|---|
| far | 25–35 % | 0.7–1.7 px | 20–50 px/s | `r_min` 0.8 px | 0.35–0.55 | dim dots, analytic alpha scaling, no streak |
| mid | 50–60 % | 1.5–3.5 px | 50–110 px/s | 0.8–1.3 px | 0.55–0.80 | 1–3 px capsules at `T_sh=1/48`; slight softness |
| near | 10–15 % | 3–8 px | 90–180 px/s | 3–7 px (cap 9) | 0.85–0.95 | round bokeh discs / short capsules; cooler rim, lower alpha via formula; slow parallax |

Example: near flake `r0=4`, `R=6`, `v=150 px/s`, `T_sh=1/48` → `a=1.56`, `A=π36+4·6·1.56=150.5`, `α=0.9·π16/150.5=0.30`; renders as a 12 px soft disc with a 3 px streak. On white, add a faint cool rim (alpha 0.10–0.14) so the disc stays visible.

**Effort:** M (capsule fragment shader, or 6–8 pre-baked streak/bokeh sprites for the CPU path). **Risks:** GPU shader capsules at 6000 flakes = many overdraws; keep near-layer count small and pre-bake streak lengths for tiny-skia. **Sources:** [S22] [read], [S23] [read], [S15] [read], [S16] [read], [S24] [read], [S25] [abstract].

---

### F6. Compositing is in sRGB, so white-on-dark edges are much weaker than intended and dark-on-white shadows much stronger. Dither the final 8-bit alpha and compensate.

**What.** Source-over in premultiplied form is `co = Cs·αs + Cb·(1-αs)` per channel [S12]. Wayland layer buffers are 8-bit values; the common case is that the compositor applies source-over to the encoded sRGB values (without linear-light colour management), though a compositor or a wgpu render target with an sRGB format may blend in linear light instead. 8-bit linear storage loses shadow precision and bands [S13]. Consequences for the common sRGB-blending case (computed here, §2.6; verify on the actual compositor):
- White flake (`Cs=1`) at `α=0.20` over black gives sRGB output `0.20` = 51/255, which decodes to only **0.033 linear** instead of 0.20. The correct encoded output would be 124/255. So faint white edges disappear on dark desktops; if you want linear coverage `c`, the sRGB alpha needed is `a = encode_srgb(c)` (e.g. `c=0.20` → `a≈0.49`).
- A black shadow at `α=0.20` over white gives sRGB 204/255 = 0.604 linear (a 40 % intensity drop) instead of the 20 % a linear blend would give. To darken by 20 % linear you only need `a = 1 - encode_srgb(1-0.20) ≈ 0.094`.
- Therefore: **white cores/highlights need higher sRGB alpha than the physically expected coverage**, while **cool shadow skirts need only small alpha** to be clearly visible on white. Our F3 numbers were chosen in sRGB space with this in mind (skirt α 0.28, core α 0.90).

**Dithering.** Quantise final alpha with an ordered threshold: `k = clamp(floor(255·a + t(x,y)), 0, 255)`, `a_out = k/255`, where `t(x,y)` is a Bayer 4×4 threshold `(M4[y%4][x%4]+0.5)/16` with `M4 = [[0,8,2,10],[12,4,14,6],[3,11,1,9],[15,7,13,5]]`, or an 8×8/blue-noise map for large flat gradients [S50]. This is unbiased (`E[a_out]=a`) and turns contour bands into fine static texture. INSIDE's GDC rendering talk explicitly credits dithering for saving subtle artwork from drowning in colour banding [S46]. Dither premultiplied RGB consistently (`round(rgb_straight · a_out)`); in sRGB blending, premultiply the sRGB-encoded values. For static snow, use screen-space/static dither so it does not swim; for moving sprites, dithering can crawl — use analytic AA and slightly higher alpha instead. Use dithering for the faint skirt/contact shadow/glint halo, where a 1/255 step is a visible band; do not let per-frame noise animate it.

**Effort:** S (3–6 ALU per fragment or one 4×4 LUT lookup). **Risks:** animated dither shimmers; dithering in 8-bit linear buffer not needed if final encode is sRGB; doing it twice loses benefit. **Sources:** [S12] [read], [S13] [read], [S14] [read], [S50] [read], [S46] [read] (metadata only).

---

### F7. Sakura petals: near-white blade, pink flush at the base, two-sided backlit glow, faint sheen, mauve shadow, shallow depth of field; measured Somei-Yoshino values are much paler than "sakura pink" stereotypes.

**What.** Somei-Yoshino flowers are 3–3.5 cm across with five white or pale-pink petals [S19]; pink comes from anthocyanin, induced by blue (~450 nm) and red light, and indoor-grown shoots stay white [S20]. Petal epidermal cells focus light 3.5–4.7× into pigmented tissue, which is why thin petals show saturated colour and strong translucency [S21]. In photographs (sampled here from three Commons images, §2.7) the blade is almost white with a pink flush strongest toward the base; the deepest colour is a rose/red-pink at the base and calyx, not the whole petal.

**Measured palette (sRGB, 5×5 px averages on 1280 px JPEG thumbnails; camera-processed, not spectrophotometric).**
- Backlit blade highlight: `#FBF4F6` `(251,244,246)`; `#F9F0F3`.
- Light blade: `#F0D7DA` `(240,215,218)`; body pink `#E4B9B6` `(228,185,182)`.
- Deeper pink toward base/overlap: `#D39590` `(211,149,144)`; `#CE8B84` `(206,139,132)`; `#C98B85` (201,139,133).
- Base cluster deepest pink: `#C17D74`; calyx/centre accent only: `#9A442D` to `#812F22` (do not paint blades this dark).
- Shaded petal on a sunlit branch: `#81898E` / `#7C7F7C` (cool grey), sunlit white `#DDE0E0`; single flower in neutral daylight: blade `#DADBDF`–`#D6D0D0`, base flush `#CBBABB` (underexposed JPEG).

**Recipe.**
- Built-in petal sprite (single detached petal, ~1.3–1.6 cm real length): base colour `#CE8B84`, tip `#FBF4F6`; `col = mix(base, tip, smoothstep(0, 0.55, t))` where `t = 0` at attachment and 1 at the notched tip; extra `#C17D74` flush in the first 12–15 %; 3–5 faint radial veins (`#D39590`, alpha 0.08–0.15).
- Two sides: front (adaxial) slightly warmer/pinker, back paler/cooler (`#F0D7DA` mid) and 15–25 % more transmissive. Pre-bake front and back variants; swap when the tumbling sign flips (and narrow x-scale during edge-on frames).
- Translucency: for backlight from behind (`back = saturate(-dot(n, L))`), add `trans = back * thin(t) * strength * trans_col`, where `thin(t)` is 0 near the thick base and 1 over the blade, `strength ≈ 0.20–0.35`, `trans_col` linear `(1.00, 0.62, 0.58)` (a pinker, more saturated transmitted colour than reflected light). `#E4B9B6`-type mid-pink is what to expect on the lit side; the backlit tip goes toward `#FBF4F6`.
- Specular sheen: subtle, matte-velvet not plastic: `spec = 0.06–0.12 * pow(saturate(dot(n, H)), 24)`, white, lit side only. Petals do not sparkle like ice; no glints.
- Soft shadow: same dual-tone logic with a mauve shadow skirt, straight `#96808E` `(150,128,142)`, alpha 0.22: on white → `(235,229,232)`; on black → `(36,31,33)`. Premultiplied 8-bit `(36,31,33, α=56)`. On petals, use less skirt than snow (10–15 % of radius).
- Depth of field for sakura: three layers. Far: 1.5–3 px Gaussian blur, scale 0.55–0.75, alpha 0.45–0.65, tint toward `#F6DDE2`; mid: sharp; near: 2–5 px blur, scale 1.4–2.0, alpha 0.65–0.8. Big foreground petals as soft pink blobs with a slightly brighter centre (no hard bokeh rim). Anime/game convention (design recommendation, not a measured claim): keep a clean two-tone gradient, omit outlines on petals, let backlit edges go almost white, and rely on loss of contrast + blur for distance rather than fading to pure white (which vanishes on a light document).
- Pile mismatch to fix: custom images currently pile up shaded as white snow. If the user's flake atlas is a petal atlas, use a petal pile palette (`#CE8B84`→`#FBF4F6` gradient + `#7BA1DA`-free cool mauve shade) or at least tint the pile height-field albedo; otherwise pink petals sit on white snow, which is visually wrong. Full sprite atlas route: 6 petal shapes × 2 sides × 3 blur levels = 36 small sprites, zero shader cost.

**Effort:** S–M (sprite atlas; shader only if drawing procedural petals). **Risks:** too saturated/dark base red on small sprites looks like red confetti; too pale looks white on white (mauve skirt + pink base gradient fix this). **Sources:** [S19] [read], [S20] [abstract], [S21] [abstract], [S45] [read] (metadata only), [S53] [read] (image sampled), [S54] [read] (image sampled), [S55] [read] (image sampled).

---

### F8. Micro-detail: overlapping rounded lobes, 2-octave noise normals, faint horizontal strata, a 2–3 px powder feather with loose grains; not uniform noise.

**What.** Snow is a rough granular medium: small-scale surface roughness can lower albedo by up to ~0.1 and increases backscatter at grazing sun [S9]; dry snow is layered because deposition is episodic, with density ranging from 0.01 to 0.61 g/cm³ (typical 0.2–0.4) [S4]. Journey's sand gets its richness from the same three ingredients: Gaussian random normals for granularity, a second ripple normal blended by steepness, and a separate sparser glitter pass [S31][S32][S34]. For 2D snow caps, the equivalent recipe synthesised from Journey's layers [S31–S34] and the reference petal/snow photos is: build the silhouette from overlapping rounded lobes, light the top-left faces, keep occlusion/cool colour in the joins, and add loose grains along the top edge; the silhouette is soft powder, not a ruler line.

**Recipe.**
1. **Lobes.** Along the pile top generate deterministic half-ellipse bumps of width 12–32 px, height 2–7 px, spaced 10–30 px with jitter; add their own normal change and a small occlusion at their base. This breaks the 1D height field's uniform pillowy look without subdividing columns; evaluable analytically or baked into a tileable detail normal.
2. **fBm normal detail.** `g(x,y) = Σ_{k=0}^{K-1} A·gain^k · noise(f·2^k·(x,y) + offset_k)`, `K=2–3`, lacunarity 2, gain 0.5; base wavelength 16–32 px for lumps (amplitude 1–3 px) and 2–4 px for grain (0.15–0.4 px). Perturb the 2D normal by its gradient: `s += ∂g/∂x`; sample in 2D `(x,y)` so vertical faces do not get streaks. Value/gradient noise with smooth interpolation is enough; use a hash or a small tileable LUT. Do not displace the silhouette with high-frequency noise; keep the top curve smooth at <2 px scale.
3. **Strata.** A low-contrast 1D band field `b(y,x) = noise1(0.35 y + 0.6 noise1(0.05 x + 0.02 y))`; draw thin darker lines where `smoothstep(0.55, 0.7, b)` and tint `-2–4 %` luma, `+1–3 %` blue; strength scaled by `(1 - n.y)` (only on cut/steep faces) and by `smoothstep(3 px, 10 px, depth)` so the fresh powder top has none. Keep opacity of bands ≤0.12. They read as compressed layers seen through the side of the pile, matching snow stratigraphy [S4].
4. **Soft powder edge.** With MSAA off, give the top edge an analytic coverage ramp 1.5–2.5 px: `cov = smoothstep(0, e, d)` where `d` = distance below the interpolated top surface, `e = 1.5–2.5 px` modulated ±25 % by low-frequency noise along `s`. Add 1–4 detached 0.5–1.5 px grains per 80 px along the crest (tiny sprites or generated points) so the edge is "powdery" rather than blurry. Keep the gradient inside the strip global; no per-quad normal offsets.
5. **Light direction and normals.** Use one key direction (e.g. top-left) and a wrap term (F2), not hard Lambert. Journey's diffuse-contrast trick `N.y *= 0.3; saturate(4·dot(N,L))` [S31] is a stylised high-contrast push designed for sand; for snow use a wrap `~0.35` and keep the shadow side lit by blue ambient, otherwise snow turns to grey rock. Journey's random-normal trick (sample a Gaussian-distributed random unit vector and tilt the geometry normal toward it) [S32] is a good way to generate the static grain normal LUT.

**Effort:** S–M. **Risks:** too much grain amplitude makes piles look like foam/sponge; regular strata look like a layer cake or plywood; strong edge noise looks like fur. **Sources:** [S9] [read], [S4] [read], [S31] [read], [S32] [read], [S34] [read], [S35] [read] (metadata only).

---

## 2. Details

### 2.1 Snow optics: the short physics that should drive the 2D model

**Albedo and spectrum.**
- Wiscombe & Warren's pure-snow model uses Mie single scattering + delta-Eddington multiple scattering, with one effective grain size parameter (50–100 µm for fine snow; ageing mimics larger grains) [S1]. Part II predicts visible albedo 96–99 % for pure snow; 1 ppmw soot lowers it 5–15 % [S2].
- SNICAR-ADv3 notes pure snow albedo >0.99 in the blue with modern ice refractive indices; the blue band is where ice absorbs least [S7].
- Antarctic spectral measurements: albedo 0.95–0.99 in UV–visible, maximum ≈0.99 at ~430 nm, remains high to 800 nm, drops to 0.45–0.75 at 1000 nm; an outlier of 1.01 at 500 nm is attributed to direct-beam directional reflectance and sensor tilt [S3]. Grenfell & Maykut similarly found largest albedos at 400–600 nm [S8].
- **Implication:** visible snow is nearly spectrally neutral and very bright. The blue in photographs is a lighting/transmission effect, not a blue pigment. Keep the direct-light albedo essentially white.

**Why snow reflects at all.** Ice is transparent in the visible; snow is a porous pile of ice grains with many ice–air interfaces, and multiple scattering turns transmitted light around so most of it exits upward [S4][S18]. Single scattering is forward-peaked because grains are much larger than visible wavelengths: asymmetry parameter `g` is about 0.8 in general and 0.886 in the aged-snow example [S4], 0.89 for snow types in TUV-snow [S6]. For aged snow `ρ≈0.3 g/cm³`, effective grain radius `a_ef≈0.5 mm`, the extinction/scattering coefficient is `K_ext = K_sca ≈ 1 mm⁻¹` (scattering every ~1 mm) [S4, Eq. 29–30]. With `g≈0.886`, reduced scattering is `μ_s'=(1-g)K_sca≈0.114 mm⁻¹`, transport mean free path `l*=1/μ_s'≈8.8 mm` (derived here from their numbers): direct sunlight is randomised over roughly a centimetre, not instantly at the surface. That supports a small (1–3 px) soft specular/SSS halo, not a big blur.

**E-folding depth (how deep blue forms).** Direct light is scattered to diffuse within millimetres, but diffuse light then decays slowly. The asymptotic flux extinction coefficient `α0(λ)` is defined by `I(z)∝exp(-α0 z)`, with e-folding depth `ε(λ)=1/α0` [S4, Eq. 23–24]; `α0 = sqrt(3(1-ω0)(1-g)K_ext)` for single-scattering albedo `ω0` close to 1 [S4, Eq. 26]. Reported e-folding depths are **5–25 cm** for most snowpacks in UV/visible, sometimes ~50 cm in coarse melt-freeze snow, and 10–20 cm around 600 nm even in clean Antarctic layers [S4]. Because ice absorption rises toward red/NIR (the same wavelength dependence that makes spectral albedo fall above ~800 nm [S3]), `ε(λ)` is longer in blue than red; light that has travelled deep is depleted in red, hence bluer. Visible e-folding is far larger than the 14 px depth currently used, so a stylised depth constant of 24–40 px (or a fraction of pile height) is more believable than a universal 14 px.

**BRDF shape.** At visible wavelengths, snow's anisotropy factor is nearly constant and close to unity for absorbing-free multiple scattering: snow is close to Lambertian; forward-scattering peaks/darkening at grazing angles grow with wavelength and absorption, and the forward peak becomes sharper and stronger at grazing illumination [S5]. The practical consequence is that a wrap-diffuse + horizon-shadow model is closer to reality than adding a strong directional specular lobe. Sparkle is a separate, sparse phenomenon (F4).

**Surface roughness.** In-situ roughness modelling finds small-scale surface roughness can reduce total albedo by up to ~0.1 and increases backscatter, especially at large solar zenith angles [S9]. So grain/lump normals should modulate shading (10–20 %), and crevices should get darker/cooler; don't assume a perfectly smooth white exhibit.

**Derived palette calculation (transparent, reproducible).** To get a defensible shadow colour rather than a guess, this report integrated a toy spectrum 380–780 nm: a 5778 K Planck sun, Rayleigh scattering `∝λ⁻⁴`, a Chappuis ozone absorption band `exp(-0.4·exp(-((λ-600)/35)²))`, and a piecewise snow albedo matching [S3] (0.975–0.99 across the visible, rolling off toward 0.92 at 780 nm). XYZ was integrated with the analytic CIE 1931 fits of Wyman et al. [S51], converted to linear sRGB, normalised to the sunlit snow luminance, and scaled so the sky-lit surface has 35 % of sunlit luminance. The pure clear-sky result is sRGB `(102,162,238)` = `#66A2EE` (linear `(0.133,0.361,0.855)`). Mixing 70 % of that linear colour with 30 % neutral linear grey 0.35 gives sRGB `(123,161,218)` = `#7BA1DA` (linear `(0.198,0.356,0.701)`), the recommended clear-sky shadow. These are **derived model colours**, not measured RGB triples; the spectral inputs and CIE fits are cited. Overcast skylight is much whiter (Mie scattering by cloud droplets), so the overcast shadow stop `#BEC8D7` is a neutral-cool grey-blue (art-directed, consistent with "all light is diffuse skylight" [S17]).

| stop | sRGB 8-bit | hex | linear RGB |
|---|---|---|---|
| lit snow | (247, 250, 254) | `#F7FAFE` | (0.930, 0.956, 0.991) |
| hard clear-sky, pure sky | (102, 162, 238) | `#66A2EE` | (0.133, 0.361, 0.855) |
| clear-sky shadow, recommended (+30 % bounce) | (123, 161, 218) | `#7BA1DA` | (0.198, 0.356, 0.701) |
| overcast shadow | (190, 200, 215) | `#BEC8D7` | (0.515, 0.578, 0.680) |
| deep snow | (92, 136, 204) | `#5C88CC` | (0.107, 0.246, 0.604) |
| crest glow, sun | (255, 246, 238) | `#FFF6EE` | (1.000, 0.922, 0.855) |
| crest glow, overcast | (232, 241, 255) | `#E8F1FF` | (0.807, 0.880, 1.000) |

**Numerical examples of the F2 formula** (derived here at `t=0`, `n.y=1`; sky = `#7BA1DA` linear, deep = `#5C88CC`, `amb_w` cap at 1):
- Open-sky shadow, horizontal (`V=1`): `0.90·sky` with no deep mix is `(117,153,208)`; the full formula (`deep_mix=0.25`) gives `(111,148,205)` — still clearly lit, not black.
- Concave flank at the repose slope limit (`α≈35°` both sides → `V≈0.43`): full formula gives `(74,100,140)` — darker and bluer.
- Deep crevice (`V≈0.2`): the bounce floor (`0.18+0.25·(1−V)=0.38`) lifts it to `(69,94,132)`; without that floor it would be much darker. This should be the darkest snow colour, not black (snow's high albedo means multiple bounce fills crevices).
- Half-lit flank (`sun_w=0.5`, full sky): full formula gives `(201,219,251)` pastel blue-white; full sun (`sun_w=1`) clips to white as expected.

---

### 2.2 1D height-field lighting: exact horizons in O(n), sky visibility, shadow, and the cheap fallback

**The geometry.** Columns `i=0..n-1` at `x_i = x_0 + i·dx` (`dx=4 px`), heights `h_i` above a base line (`y_base`), screen y increasing downward so world height is `-y`. Slope `s_i = (h_{i+1}-h_{i-1})/(2dx)`; in y-up coordinates, tangent `(1, s_i)/√(1+s_i²)` and normal `n_i = (-s_i, 1)/√(1+s_i²)`. Use the same slope for the strip's shared vertices.

**Exact upper-horizon stack (verified here).** Looking left from point `i`, the elevation angle of the horizon at point `i` looking left is `α_L[i] = max_{j<i} atan2(h_j - h_i, (i-j)dx)`. The maximiser is the tangent point from `(i,h_i)` to the **upper convex hull** of points `0..i-1`. Inserting `(i,h_i)` into the hull pops points that are not on the upper hull; the vertex left on top after popping is exactly that tangent point. Each point is pushed and popped once → amortised O(n). Pseudo-code:

```text
function left_horizons(h[0..n-1], dx):
    st = empty stack of indices      # upper convex hull, x increasing
    aL[0..n-1] = -PI/2
    for i = 0..n-1:
        while st.size >= 2:
            a = st[-2]; b = st[-1]
            # cross((b-a, h[b]-h[a]), (i-b, h[i]-h[b])) >= 0  => not upper-hull (collinear counts too)
            if (b - a)*(h[i] - h[b]) - (h[b] - h[a])*(i - b) >= 0:
                st.pop()
            else:
                break
        if st.size >= 1:
            j = st[-1]
            aL[i] = atan2(h[j] - h[i], (i - j) * dx)
        st.push(i)
    return aL

aR = reverse( left_horizons(reverse(h), dx) )
```

I checked this algorithm against the brute-force `max_{j<i} atan2(...)` on 10,000 random arrays of length 3–22: zero mismatches. The convexity test is independent of `dx` for uniform columns. Timonen & Westerholm compute exact horizons for a set of azimuthal directions in time linear in field size × directions [S10]; Timonen's later line-sweep ambient obscurance inserts points incrementally and answers "largest occluder" in amortised O(1) per query, with occluder radius not affecting runtime [S11]. This 1D version is the same idea specialised to a single vertical cross-section, with no need for azimuthal samples.

**Sky visibility and ambient occlusion.** With `α_L, α_R ∈ [-π/2, π/2]` and `x⁺ = max(0,x)`:

```
V_cos[i] = clamp(1 - 0.5 * (sin(max(0, α_L[i])) + sin(max(0, α_R[i]))), 0, 1)
```

This is the fraction of cosine-weighted irradiance from a uniform sky in the vertical cross-section: a horizon at elevation `α` removes `∫_0^α cosθ dθ = sin α` from that side's unit hemisphere integral [derived here]. It ranges from 1 (flat/open) to 0 (vertical walls on both sides); a single vertical wall gives 0.5. For a V-groove at the repose slope 0.7 (`α=34.99°`, sin=0.574), `V=1-0.574=0.426`. Use `V` as the ambient/sky weight, and optionally `1-V` as "occlusion" for extra valley blue/deep mix. This is an ambient **obscurance** (visibility of the sky), not a physically exact 3D view factor for an extruded ridge, but it responds correctly to the silhouette the viewer actually sees and to local crests/valleys.

**Directional self-shadow.** Let `L=(Lx,Ly)` be the unit vector **toward** the light (y up). The sun elevation is `elev = atan2(Ly, |Lx|)`. The relevant horizon is `α_L` if the light comes from the left (`Lx<0`), else `α_R`. Then

```
sunVis[i] = 1 - smoothstep(elev - w, elev + w, h_side)
```

where `smoothstep(e0,e1,x)` clips to 0→1 between edges and `w = 0.04–0.08 rad` (2–5°). Below `elev-w` fully lit, above `elev+w` fully occluded. If `Lx≈0`, light is overhead and `elev≈π/2` so nothing is occluded in a height field. This is exact hard shadow for `w→0`; `w>0` is a cheap art-directed penumbra with fixed screen-space width, not a physical sun-disc computation. Combine with wrapped diffuse `saturate((dot(n,L)+0.35)/1.35)` so slopes facing away darken softly before the horizon shadow takes over.

**Crest / valley mask from curvature (for SSS, micro AO, and as fallback).** Blur the height row with a Gaussian or 3-pass box of σ corresponding to 8–24 px (2–6 columns):
```
b[i] = (G_σ * h)[i]
c[i] = (h[i] - b[i]) / (2σ_px)          # dimensionless, positive at crests, negative in valleys
crest[i]  = clamp(k_c * c[i], 0, 1)
valley[i] = clamp(-k_v * c[i], 0, 1)
```
For a Gaussian, `G_σ*h - h ≈ (σ²/2)h''`; dividing by `2σ` gives a normalised curvature-like value; `k_c,k_v≈0.5–1.5` tune strength. Use `crest` for the top-edge subsurface glow (`thin * crest`), `valley` to add deep mix and a small cavity darkening `ao_c = 1 - 0.35·valley`. This is much cheaper than horizon sweeps (O(n) with sliding boxes) and is also the right tool for **micro** cavities: the silhouette-scale shadows should use horizons, the grain-scale detail can use `h_micro - blur(h_micro)`. It is **not** a substitute for directional self-shadowing (a tall cliff can have zero local curvature at its top but cast a long shadow); Timonen-style horizon sweeps are already so cheap at n≈480 that curvature should be the fallback for per-frame deformation only, not the primary AO.

**Contact shadow against the window edge.** Two effects: (1) on the window ledge, draw a soft quad 5–6 px tall below `y_base`, straight `#606E8A`, alpha `0.32 → 0` linearly or `(1-t)^1.5`; (2) on the snow side, if the pile overhangs, darken the bottom 2–3 px with sky-colour mix `×0.85`. Because `V` at the base is naturally high on open ledges, the horizon term alone will not produce this contact line; it must be an explicit small quad (or a per-column base darkening attribute). At the bottom screen row, use the same band clipped to the screen; on white desktops it seats the snow visually, on dark desktops it disappears harmlessly. Dither its alpha.

**What to store per column (vertex attributes).** `pos_top = (x_i, y_base - h_i)`, `pos_bottom = (x_i, y_base)`, `y_surface = y_base - h_i`, `V`, `sunVis`, `crest`, `slope`, and optionally `valley`. Interpolate `y_surface`, `V`, `sunVis`, `crest` across x; compute micro slope/noise and depth `depth = y_surface - y` in the fragment shader. Recompute the attributes only when the height row changes (pile rebuild or disturbance); during calm frames the vertex buffer is static. Total CPU work for 1920 px at 4 px columns: 480 columns, ~960 stack operations per side plus trig; sub-millisecond per dirty frame on any laptop. For multiple windows, sum their top-edge column counts; still tiny unless dozens of wide windows are all disturbed.

**Cheap depth tint.** `t = clamp(depth / D, 0, 1)`, `D = 24–40 px`; `deep_mix = 0.25 + 0.45·t^1.2` inside `mix(sky_lin, deep_lin, deep_mix)`; never use depth measured along a local normal (the existing bug). For shallow piles `D` can be `clamp(0.35*h_max, 12, 40)` px so small piles don't become all blue.

---

### 2.3 2D snow-cap style: what matte painters and 2D/3D artists actually do

**What generalises from Journey's sand [S30–S35].**
- **Diffuse contrast:** Journey's custom diffuse is `N.y *= 0.3; NdotL = saturate(4·dot(N,L))` instead of Lambert [S31]. It compresses the terminator and makes dune forms read. For snow, keep the *intent* (readable forms, stronger form contrast than physical Lambert) but use wrap lighting because snow's multiple scattering fills shadows; a `N.y` squash plus `wrap≈0.35` is a reasonable hybrid.
- **Granular normals:** Journey samples a random texture (Gaussian-distributed unit vectors) and tilts the geometry normal toward it by an artist-set amount [S32]; this is a normal-map technique, so it changes lighting without geometry and is stable while lights move. In our case, the micro-normal should be a static tileable 2D normal/grain map sampled in surface coordinates; it can be generated once (Gaussian or blue-noise-filtered), never per frame.
- **Ripples:** Journey blends a shallow-dune and a steep-dune ripple normal map by steepness, procedurally altering normals, not geometry [S34]. Snow analogue: small wind ripples/sastrugi on flat tops and lee faces (anisotropic 2D noise stretched 4:1 horizontally, amplitude 0.3–1 px normal tilt); fade them out on vertical cut faces and near freshly disturbed snow. For 2D snow this is optional garnish; keep it very subtle.
- **Rim and glitter:** Journey's stack also includes a Fresnel-style rim (listed in Zucconi's Part 1 overview [S30]) and a separate glitter pass from random mirror orientations, gated by reflected direction vs. view [S33]. A Fresnel rim is less appropriate for matte snow; the sparse glitter pass is essential (F4).
- **GDC talk:** John Edwards' "Sand Rendering in Journey" is the primary source Zucconi follows [S35][S30]; I verified the video title/author via YouTube metadata but did not watch it, so all formulae above are cited from Zucconi's write-up [S31–S34].

**What 3D AAA snow work contributes — and what does not fit.**
- *Rise of the Tomb Raider* "deferred snow deformation" decouples deformation logic from geometry: the snow render pass reconstructs depressions/elevations from a height map while adaptive tessellation keeps vertex cost down; memory footprint 4 MB [S42, abstract]. For the overlay the transferable idea is "the 1D height row is the single source of truth; derive normals, AO, shadow and depth tint at render time". The tessellation/deferred 3D machinery itself does not fit.
- GDC 2023 "Reinventing the Wheel for Snow Rendering" (Santa Monica Studio) is about rewriting snow *displacement* and artist tooling, with a visual breakdown of components [S43, metadata]. Again: height-field source of truth and component separation, not a 2D shading recipe.
- GDC 2014 "Deformable Snow Rendering in Batman: Arkham Origins" (Colin Barré-Brisebois) covers deformable snow surfaces and DX11 tessellation [S44, metadata]; same caveat.
- GDC 2011 "Approximating Translucency for a Fast, Cheap and Convincing Subsurface Scattering Look" (Colin Barré-Brisebois, EA Montreal) is the classic production talk on cheap wrap/backlight translucency [S45, metadata]. Its slides are behind GDC Vault login; I did not read the formulae, so the petal transmission term in §2.7 is derived here, not copied from that talk.
- **Frostbite-specific snow**, **Trials**, **Steep**, **SSX**, and **Ori**: I could not find an accessible primary snow-shading write-up for these (GDC Vault searches return unrelated talks such as SSX audio/world building and a Steep query returns Riders Republic world tools). Do not port anything claimed about them from memory; the verified, relevant production sources are the GDC talks above and Journey.
- **INSIDE:** the GDC 2016 rendering talk describes "uncompromisingly simplistic" 2D-like presentation, lights authored as separate diffuse/specular/bounce entities, "analytic primitive-based ambient occlusion" and dithering specifically to remove colour-banding [S46, metadata]. Those three principles are directly usable here: separate bounce/ambient from key light, use analytic AO of the 1D height field, dither final 8-bit gradients. The separate "Temporal Reprojection Anti-Aliasing in INSIDE" talk [S47] is about a 3D TAA buffer; the overlay has no reprojection buffer, so sub-pixel stability must come from analytic coverage/alpha scaling (F5) instead.

**Sprite-based snow caps (2D game artists).** The robust recipe is a small set of hand-shaped cap sprites/tiles (2–4 lobes each) plus a strip mesh for piles; avoid drawing each pile as a stack of unrelated quads. Make the top edge brighter and warmer than the body; underside/join cool and darker; add 2–3 small loose grain sprites at the crest; keep the interior value range narrow (lit body `#F7FAFE`, shade `#7BA1DA`) so the form reads by hue, not just value. On a white desktop, the cool shadow shapes and skirt carry the silhouette; on dark, the lit body does. Dithering is part of the style, not a post-process afterthought.

---

### 2.4 Glints and sparkles: literature, what fits, what does not

**Real statistics.**
- Discrete stochastic microfacet models treat glints as a sparse set of mirror facets with normals drawn from an NDF; rendering requires counting facets in the pixel footprint that reflect light to the eye [S41] [snippet] (described in [S38]).
- Zirr & Kaplanyan's real-time method uses a biscale NDF and procedural detail hierarchy, estimating pixel footprints across LODs to render sub-pixel glints stably and without temporal aliasing [S37, abstract].
- Deliot & Belcour cast glint counting as a binomial process: with `N(P)` facets in pixel footprint `P`, `c = D(n)/R · b(N(P), R·D(h)/D(n))`; the expectation is `N(P)·D(h)` [S38, Eq. 4]. `R` is a user control for local glint amount; the `D(n)` factor keeps probability in `[0,1]`. Their paper exists because naive binomial/LOD blending gives wrong statistics and anisotropic filtering is expensive; their method is faster than Zirr & Kaplanyan and Chermain et al. [S38].
- Chermain et al. 2020 give a procedural, physically based, energy-conserving glint BRDF using a precomputed dictionary of filtered 1D NDFs; it is the visual reference in [S38] but does not support GGX and is a 3D patch-based method [S39] [snippet] (described in [S38] §7). Wang & Bowles 2016 is the journal follow-up to the snow sparkle talk, "A robust and flexible real-time sparkle effect" [S40] [snippet] (cited in [S38]).
- I found no paper by "Kelemen" on robust sparkles; the robust-sparkle reference is Wang & Bowles 2016. Treat that name in the prompt as a possible conflation.

**Why the 3D glint papers do not fit here.** They solve *spatial aliasing of a microfacet surface under a changing pixel footprint* (binomial counting, LOD blending, anisotropic grids). A 2D overlay has no textured 3D surface, no camera-motion footprint and no precomputed NDF: the artist simply chooses how many glint sites exist. Implementing binomial counting here would add huge complexity for no visual gain. What transfers is the *statistical shape*: rare successes, full-brightness events, heavy-tailed intensities, and temporal/spatial coherence of site identity.

**What the Bowles & Wang snow-sparkle slides actually do [S36, read].**
- Motivation: sparkle is hard with normal maps, wanted procedural sparkles across a large depth range, independent of lighting, present in shadows and indoors.
- Base algorithm (from Shopf): intersect a jittered 3D grid of sparkle kernels with the rendered snow surface; a shading point finds the nearest grid centre and lights up if it is inside the kernel.
- Fixes they found necessary: (1) **round kernel** instead of pointy shapes ("scaled square distance from sparkle center", graceful when scaled down); (2) multiply sparkle size by view depth `Z` so it projects consistently, and use **logarithmic grid scale steps** (base 1.3 worked for them) instead of continuous grid scaling, which caused gross flicker; (3) jitter **only the sparkle centre**, not every grid lookup — jittering lookups compressed/expanded kernels and aliased badly; (4) view vector dependence to make sparkles change as the view changes, using the *modulus before normalising* so the offset keeps changing with distance; (5) add a **time component** so sparkle persists when the viewpoint is stationary; (6) anisotropic footprint at grazing angles by stretching the kernel along the projected view direction. Result: artists could push sparkle size to ~1–2 px without noisy flicker.
- Their shader (notes slide 46) shows the structure: `pos = grid_sparkle_dense * objPos + time + view_amount * normalize(w_view_dir)`; `grid_index = floor(pos)`; jitter `grid_center`; `l2 = dot(new_offset,new_offset)`; if `m_ss > l2`, `lend = ((1-l2)-m_ss)/(1-m_ss)`, `glittering = 20*lend`. Time is a slow triangular offset: `time = 0.2*abs(frac(time*i_time_factor)-0.5)`. That is exactly the kind of slow, deterministic time drive that avoids noise.

**Adapting to 2D without depth levels.** In 2D there is no perspective grid to step; use one cell size in surface pixels. Use the grid only as a cheap **site generator** on the pile surface (x along top, depth below top) or on flake sprites; then apply the temporal envelope and pointer-light gate. If you want the glints to "slide" rather than blink, shift the sampling coordinate by a slow vector (Bowles-style time offset, `±0.2` cell amplitude) plus wind; if you want embedded glints that blink in place, keep coordinates fixed and modulate `e(t)`. Both are stable; do not mix fast coordinate scroll with random per-frame amplitude.

**Temporal recipe tuning.** `T=1.2–3.0 s` and exponent 8 gives a pulse ~0.2–0.5 s wide, visible at 60 fps as a quick sparkle, not a campfire flicker. For a wind gust, multiplying rate by up to 1.8 gives a brief flurry. The pointer should be a *light* (reflection alignment of fixed per-site normals), not a brush that paints random white dots; that way moving the pointer across a pile gives directional glitter that follows the surface normal distribution [S33][S38]. In LDR, cap glint core at white and make the core small (1–1.5 px); the halo makes it readable on white, the core on dark.

**Shadertoy.** The Bowles & Wang notes link a Shadertoy implementation: `https://www.shadertoy.com/view/llsSW8` [S36 notes, slide 13–14; S52]. Shadertoy returned 403 to this research agent, so I did not read the code or its licence; use the talk's algorithm, which is fully reproduced in the notes, and do not copy the Shadertoy code without checking its licence.

---

### 2.5 Falling flakes: motion blur, circle of confusion, bokeh, energy and real snowfall statistics

**Shutter and streak length.** Camera pixels integrate radiance over exposure time `T_exp`; a drop (or flake) is over a given pixel for only a short fraction of the exposure, so the measured pixel is a time average and fast motion makes the object look transparent [S23, Eq. 15–18]. For a flake speed `v` (screen px/s) and virtual shutter `T_sh`, the streak extension beyond its own radius is `L = v·T_sh`; total footprint length `L+2r0`. Garg & Nayar's rain renderer rotates/scales a streak texture along the velocity, applies camera defocus as a depth-dependent Gaussian blur, and uses `I_r = (1-α)I_b + α I_streak` with `α = 2r0/(v T_exp)` [S22]. Their rain drops are generally brighter than the background under overcast sky [S23]; **snow is not** — against a bright overcast sky flakes can appear as darker/transparent silhouettes [S49] — so snow needs the dual-tone treatment (F3), not rain's additive/alpha-over-white assumption.

**Circle of confusion (thin lens).** With focus distance `S1`, object distance `S2`, focal length `f`, f-number `N` and aperture diameter `A=f/N`, the blur-circle diameter on the sensor is
`c = A·|S2-S1|/S2 · f/(S1-f) = |S2-S1|·f² / (N·S2·(S1-f))` [S15].
Convert to pixels: `c_px = c · W_px / sensor_width`. For a full-frame 36 mm sensor rendered 1920 px wide, 50 mm `f/2.8`, focused at 4 m [computed here]:
`S2=1 m → 36.2 px; 2 m → 12.1 px; 8 m → 6.0 px; 20 m → 9.6 px; ∞ → 11.6 px`. So near snow (1 m) would be enormous; a 3D photo with snow in front of the lens gets giant bokeh. For the overlay, don't compute a physical camera: assign per-layer `R` (far 0.8 px, mid 0.8–1.3 px, near 3–7 px, hard cap ~9 px), optionally scaling `R` mildly with depth. The physics is useful because it tells you (a) blur is asymmetric around focus, (b) background flakes at infinity converge to a finite `f²/(N(S1-f))` disc, not to infinity, and (c) foreground flakes just outside the near focus grow fast — hence the few large foreground discs.

**Bokeh appearance.** Out-of-focus points image the aperture: generally a round disc uniformly lit, brighter near the edge or near the centre depending on spherical aberration; the "soap-bubble" look is a brighter rim; stopped-down bladed apertures make polygons [S16]. For snow, use a round disc with a 1 px smoothstep AA edge and optionally a subtle 15–25 % rim brightening (`smoothstep(0.6R,0.93R,r)`). A Gaussian blob is the wrong shape for large defocus: it reads as a glow sprite, not a lens disc. For tiny flakes, a soft Gaussian dot is fine because the CoC is sub-pixel.

**Energy conservation, unified.** Derivation above: the capsule swept by a disc of radius `R` moving half-length `a` has area `πR² + 4Ra`, so uniform-alpha energy conservation gives `α_capsule = α0 π r0²/(πR²+4Ra)`. Special cases: pure defocus `a=0` → `(r0/R)²`; pure motion blur `R=r0` → `π r0/(2L)` ≈ `1.57 r0/L`; motion-blurred defocus → capsule, not a Gaussian. The Garg/Nayar 1D result `2r0/(vT)` is the same order (their rectangular/chord treatment differs by π/4); use the capsule formula if you draw capsules. If a flake is semi-transparent (`α0<1`), multiply through; if several flakes overlap, source-over accumulates normally.

**Sub-pixel stability.** At radius `< 1 px`, a disc's coverage on the pixel grid changes sharply as its centre moves, causing flicker and apparent blinking; clamp `R≥r_min=0.75–1.0 px` and multiply alpha by `(r0/r_min)²`. This is the 2D equivalent of stable glint anti-aliasing under changing footprint [S37]. The dual-tone skirt is rendered at the clamped radius, so a tiny flake on a white desktop still leaves a tiny cool dot instead of vanishing/appearing.

**Atmospheric fading.** Distant flakes: smaller, slower, less contrast (alpha ×0.4–0.6), slightly cooler/greyer, and more blurred by CoC. Do not fade them to white on a light desktop; fade their *alpha* and keep the cool skirt proportional. Wind/turbulence can shear streaks; add the wind vector to flake velocity before computing capsule direction, so gusts make diagonal streaks. Cap streak half-length `a` at ~12 px (or 16 px near) to avoid long white bars.

**Real snowfall statistics to parameterise sprites.**
- MASC (two months, Wasatch Front, Utah): median `Dmax=1.7 mm` [1.2, 2.4] mm; median equivalent radius 0.65 mm [0.47, 0.90]; aspect ratio 0.71 [0.57, 0.83]; orientation 36° [18°, 56°]; fall speed **0.53 m/s [0.18, 1.03] m/s**; typical dimensions of order 1 mm and fall speeds of order 1 m/s agree with prior literature [S24]. Graupel events had mean diameters 2–4 mm; aggregates were larger, more complex, slower and lower aspect ratio [S24].
- Aggregate geometry: most large snowflakes are irregular aggregates of plates/columns/dendrites, not symmetric stellar crystals; maximum dimension is approximately lognormal for a given monomer number and mass [S25, abstract]. Use a lognormal-ish size distribution (many 2–4 px flakes, tail to 10–16 px near bokeh) and mostly irregular blobs; reserve star shapes for the few small/medium “hero” sprites.
- Rendering-size mapping is an artistic choice; physically 1.7 mm at typical screen viewing is only a few px unless very near. The bokeh layer represents near flakes that are large on screen precisely because they are out of focus and close. I did not find a published luminance/brightness distribution for falling flakes in footage; treat opacity and brightness per layer as art-directed, with per-flake opacity variation as in Snow100K [S26] and a heavy tail for the few large bokeh flakes.

**De-snowing / driving-simulator literature (the closest thing to a snow rendering equivalent).**
- Snow100K (DesnowNet): composites a snow-free image `y` with a snow mask `z` and colour/aberration map `a`: `x = a⊙z + y⊙(1−z)` [S26, Eq. 1]. 5.8k base masks were produced in Photoshop for small/medium/large particles with different densities, shapes, movement trajectories and transparencies; images normalised to 640 px on the long side; three subsets combine small, medium, large masks [S26]. So even the standard synthetic snowfall benchmark uses **2D alpha-composited masks in sRGB-like image space**, not a physical scattering renderer. This is evidence that careful sprite/mask design, opacity variation, multi-scale layers and streak/veil compositing are sufficient for realistic-looking snowfall in 2D images.
- CSD (Chen et al. 2021, "ALL Snow Removed") and SRRS (Chen et al. 2020, "JSTASR") are larger desnowing benchmarks; Ye et al. describe snow scenes as containing snowflake, snow streak and veiling components, with the formation model `I = K·T + A(1−T)`, `K = J(1−ZR) + C·Z·R` (scene radiance `J`, snow mask `Z`, chromatic term `C`, veil/transmission) [S27, Eq. 1; datasets S28, S29]. I read the model in [S27] and only the metadata of the CSD/SRRS papers; their per-flake size distributions were not verified here.
- Garg & Nayar's rain papers are the closest full physical rendering treatment (streak texture, lighting, defocus, exposure, compositing) [S22][S23]; there is no equally complete published snow-streak renderer that I found. For driving simulators, the desnowing benchmarks and MASC statistics are the practical sources; treat Snow100K's mask approach as the baseline and add the capsule/dual-tone/capsule energy physics above for the overlay.

---

### 2.6 Light backgrounds, dark backgrounds, and source-over in sRGB

**What photographs and painters do.**
- Bright snowflake on dark background; bright background with **transparent silhouette** of the snowflake when backlit on glass — both presentations exist depending on lighting [S49]. So a snowflake is not intrinsically a white object; it is a translucent scatterer whose contrast reverses with the background.
- Impressionist snow scenes use coloured (blue) shadows: Monet's *The Magpie* (1868–69) shows sunlit snow with blue shadows and is cited as one of the first uses of coloured shadows [S48]. The artistic lesson is the same as the physics: warm/neutral light on forms, cool colour in shadow, never pure white + grey.
- Somei-Yoshino photographs (and the anime-style treatment recommended here, for which no primary production source was accessed): the light blade stays near-white; the darker base and overlapping petal shadows carry form; white petals on white are separated by pink base, overlap edges and mauve/grey shade.

**Source-over and the "alpha > colour" condition.** A compositor that blends encoded sRGB values computes, per channel, `out = C_src·α + C_dst·(1-α)` [S12]. For a layer buffer with premultiplied alpha this is `out = rgb_premul + C_dst·(1-α)`. To be visible on both pure black (`C_dst=0`) and pure white (`C_dst=1`):
- On black: `out_black = rgb_premul`; need at least one channel sufficiently above 0. For `#7086A6` × 0.28 → premultiplied 8-bit `(31,38,46)` — visible on black (~1.37:1 contrast; subtle, atmospheric).
- On white: `out_white = rgb_premul + (1-α)`; with `α=0.28`, `(31,38,46)/255 + 0.72 = 0.842,0.869,0.900` → `(215,221,230)` — a visible grey-blue veil. In general it darkens if `rgb_premul < α` (equivalently straight colour luminance <1) and lightens if `rgb_premul > 0`. Both hold for every mid-tone blue-grey: **alpha greater than premultiplied colour** is literally the darkening condition; any nonzero premultiplied colour gives some lightening on black. A white source (`rgb_premul = α`) only lightens; a black source (`rgb_premul = 0`) only darkens. Any mid-tone cool blue-grey does both; the values in the table are tuned for snow.

**Exact sprite/pile numbers** (straight sRGB, sRGB-space alpha; from the arithmetic in F3):
| element | straight sRGB | α | on white | on black |
|---|---|---|---|---|
| flake skirt | (112,134,166) | 0.28 | (215,221,230) | (31,38,46) |
| flake cool rim | (169,192,222) | 0.78 | (188,206,229) | (132,150,173) |
| flake core | (247,250,254) | 0.90 | (248,250,254) | (222,225,229) |
| pile lit body | (247,250,254) | 0.96 | (247,250,254) | (237,240,244) |
| pile shade body | (123,161,218) | 0.86 | (142,174,223) | (106,138,187) |
| contact shadow | (96,110,138) | 0.32 base → 0 | (204,209,218) base | (31,35,44) base |
| petal shadow skirt | (150,128,142) | 0.22 | (235,229,232) | (36,31,33) |

If the overlay is rendered and blended internally in linear light (e.g. wgpu sRGB render target inside your own layer), the same straight/algebra still works but use linear RGB for `rgb_premul`; the *compositor-over-desktop* step may still be sRGB, so design the layer's final encoded result with the table above. Verify on a real white window and a real black terminal; do not trust gamma-blind previews.

**sRGB vs linear arithmetic (derived; [S14]):**
| operation | sRGB-space blend | linear-space blend (then encoded) |
|---|---|---|
| white at α=0.20 over black | 51/255 (linear light 0.033) | 124/255 (linear light 0.20) |
| white at α=0.35 over black | 89/255 (linear 0.100) | 160/255 (linear 0.35) |
| white at α=0.50 over black | 128/255 (linear 0.216) | 188/255 (linear 0.50) |
| black at α=0.10 over white | 230/255 (linear 0.79) | 243/255 (linear 0.90) |
| black at α=0.20 over white | 204/255 (linear 0.604) | 231/255 (linear 0.80) |
| black at α=0.35 over white | 166/255 (linear 0.381) | 211/255 (linear 0.65) |

Compensation formulas: for a desired linear-light contribution `c ∈ [0,1]` of white over black, set sRGB alpha `a = 1.055·c^(1/2.4) − 0.055` (with the linear segment below 0.0031308), e.g. `c=0.10→a=0.349`, `c=0.20→a=0.485`, `c=0.50→a=0.735`. For darkening white by a linear fraction `d` using a dark/black source, set `a = 1 − encode_srgb(1−d)`; e.g. `d=0.10→a=0.043`, `d=0.20→a=0.094`, `d=0.50→a=0.265`. This is why the 0.22 petal skirt on white is actually a rather strong (≈17 % linear) shadow; do not raise it to 0.5.

**Glints on white.** Pure white glints are invisible on white. The dual-tone glint (white 1 px core + 2–3 px `#7086A6` halo alpha 0.16–0.22) appears as a tiny bright sparkle on dark and a tiny cool shimmer on white. Do not draw large white star sprites on an unknown background; on white they only make the snow look dirtier/washed or vanish.

---

### 2.7 Petals in detail

**Colour measurements from real Somei-Yoshino photographs.** Three Commons photos were downloaded as 1280 px thumbnails and sampled with 5×5 px averages (Pillow, sRGB JPEG; no colour management). File pages and licences: `Somei-yoshino (25891754750).jpg` (CC BY 2.0) [S53], `Cherry blossoms (Somei Yoshino), Nagai Botanical Garden, April 2026 -1488.jpg` (CC BY-SA 4.0) [S55], `2024-04-09 18 19 48 A Yoshino Cherry flower … Ewing Township … .jpg` (CC BY-SA 4.0) [S54]. Values are **measured from JPEGs**, so white balance/exposure/compression are baked in; use them as palette anchors, not as albedo.

| sample | sRGB 8-bit | hex | linear RGB | source / note |
|---|---|---|---|---|
| backlit blade highlight | (251,244,246) | `#FBF4F6` | (0.965,0.905,0.922) | S53 top petal (700,100) |
| backlit highlight 2 | (249,240,243) | `#F9F0F3` | (0.947,0.871,0.896) | S53 (740,80) |
| light blade | (240,215,218) | `#F0D7DA` | (0.871,0.680,0.701) | S53 (640,520) |
| body pink | (228,185,182) | `#E4B9B6` | (0.776,0.485,0.468) | S53 (760,760)/(800,800) |
| deeper pink | (211,149,144) | `#D39590` | (0.651,0.301,0.279) | S53 (1020,700) |
| base flush | (206,139,132) | `#CE8B84` | (0.617,0.258,0.231) | S53 dark fold near base (740,600) |
| deep base cluster | (193,125,116) | `#C17D74` | (0.533,0.205,0.175) | S53 (1160–1200, 560–590) |
| base/centre red accent | (129,47,34) | `#812F22` | (0.220,0.028,0.016) | S53 calyx/deep centre (1220,780); not a blade colour |
| shaded blade (sunlit branch) | (129,137,142) | `#81898E` | (0.220,0.250,0.270) | S55 (810,450) |
| sunlit white blade | (221,224,224) | `#DDE0E0` | (0.723,0.745,0.745) | S55 (760,440) |
| neutral-daylight blade (underexposed) | (218,219,223) | `#DADBDF` | (0.701,0.708,0.738) | S54 (350,450) |
| neutral-daylight base flush | (203,186,187) | `#CBBABB` | (0.597,0.491,0.497) | S54 (700,420) |
| DOF haze suggestion | (246,221,226) | `#F6DDE2` | (0.922,0.723,0.761) | art-directed; matches far blossom haze in S53 |

The photos agree with the botany: S54's flower in neutral daylight is almost white with only a faint pink cast; S53's cluster is pinker overall because of overlapping translucent petals, base flower colour and warm processing; S55's branch shows cool grey shaded petals and neutral sunlit whites. None look like saturated `#FFB7C5`.

**Anatomy/optics driving the shading.**
- Flower 3–3.5 cm across, five white/pale-pink petals [S19], so a single detached petal is ~1.3–1.6 cm long. Petals are thin enough that backlight passes through them; conical epidermal cells focus light 3.5–4.7× into pigmented interiors [S21], making thin areas more saturated and bright than a simple opaque Lambertian surface would be.
- Anthocyanin is the pink pigment; its biosynthesis is light-induced (blue 450 nm most effective, red also involved; indoor shoots flower white) [S20]. This supports stronger colour near the base/veins where pigment accumulates and a pale thin margin.
- For a 2D sprite, two-sidedness + translucency is more important than exact BRDF: a front-lit petal shows near-white reflected light with pink flush at the base; a backlit petal glows warm-pink through the blade with a brighter thin margin and darker thick base/veins. A "front" and "back" variant plus a "backlit" variant covers most flakes.

**Shading equations (derived, consistent with §2.1 but tinted for petals).**
```
base_col = mix(#CE8B84, #FBF4F6, smoothstep(0.0, 0.55, t))      # t=0 at base, 1 at tip, linear or sRGB interpolation
veins    = (1 - min(1, |sin(3..5 * angle)| ...))                 # optional; or bake into sprite
reflect_lin = base_lin * (amb_col * amb_w + key_col * wrap(N·L))
trans_col_lin = (1.00, 0.62, 0.58)                               # pinker than reflected
thin(t) = smoothstep(0.10, 0.55, t)                              # thick base, thin blade
trans = trans_col_lin * back * thin(t) * 0.28 * backlight
spec  = 0.08 * pow(saturate(dot(N,H)), 24) * key_w              # subtle, no glint
col_lin = reflect_lin + trans + spec
```
`back = saturate(-dot(N,L))` for light coming from behind the petal in 2D. Keep `trans` ≤ 0.35 so thin petals get a glow but don't blow out to white; the transmitted colour of a light-pink petal is still pink, not red. For overcast/day, ambient `amb_col` neutral/cool; for sunset, key becomes warm `#FFD9C8` and trans glow warms. A pre-baked sprite can simply use three palettes (front, back, backlit) and a global multiplicative tint (`vertex colour`) for time-of-day; no per-pixel lighting needed.

**Soft shadow, DOF, motion.**
- The mauve skirt (`#96808E`, α 0.22) is the petal analogue of snow's blue skirt; it separates petals from white documents. Tree-side/crowd depth can also cast a soft 2–4 px shadow on petals behind; on an overlay this is optional and should stay tiny.
- Sakura is strongly associated with shallow DOF in photography and anime: far petals as small, low-contrast, pale-pink blurred shapes; mid petals sharp; near petals large, soft, semi-transparent pink blobs. Use per-layer Gaussian blur (pre-baked σ 1, 2, 4 px variants) with alpha reduction; do not use icy white bokeh discs for petals.
- Motion: flutter + tumble. Swap front/back sprite and scale the cross-axis by `|cos(roll)|` as the petal turns edge-on; at edge-on it becomes a thin darker pink line (the petal's thickness/vein), which is a nice anime-like cue. Current code only spins in-plane, so adding a scalar `roll` (or two sprite variants) is enough for a big realism jump; full 3D orientation is not required.

---

### 2.8 Dithering, banding and gamma in 8 bits

**Where banding appears.**
- Any 8-bit gradient has 255 levels; faint alpha gradients are worst because the whole visible range may be only 0–30 levels. Example: a soft shadow/skirt spanning alpha 0–0.05 (13 levels) over 60 px gives bands 4–5 px wide. On a uniform white document these contour lines are easy to see.
- The problem is worse if you quantise intermediate premultiplied RGBA, then resize/composite: rounding twice adds steps. Compute floats through the shading stage, dither once at the final 8-bit encode.
- 8-bit **linear** buffers are worse than sRGB for dark gradients; GPU Gems 3 notes storing linear pixels in 8-bit loses precision in low light and can cause banding when converted back [S13]. Keep 8-bit buffers sRGB-encoded (or 16-bit float) and dither the final encode.

**Ordered dither recipe (static, cheap).**
For each channel value `a ∈ [0,1]` (alpha or colour, in the encoding you output):
`k = clamp(floor(255·a + t(x,y)), 0, 255)`, `out = k/255`, where `t(x,y)` is a threshold in `[0,1)`. Use Bayer 4×4 `t = (M4[y&3][x&3] + 0.5)/16`:
```
M4 =  0  8  2 10
     12  4 14  6
      3 11  1  9
     15  7 13  5
```
or an 8×8 Bayer matrix (64 threshold levels) for smoother result; blue-noise ordered textures are best if available. Unbiasedness: if `255a = m + f` (`m=floor`, `f∈[0,1)`), `k=m+1` only when `t≥1−f`, which happens with probability `f`; hence `E[k]=255a`. Surma's Ditherpunk article shows the threshold-map view: ordered dithering is thresholding against a fixed pattern, and Bayer matrices are the standard multi-level family [S50]. INSIDE's rendering talk describes using dithering to remove colour banding in its subtle artwork [S46, metadata].

**Practical rules.**
1. Dither the **final** 8-bit values of the layer buffer; alpha is coverage and is linear, RGB is whatever encoding you write (sRGB). Do not dither in the shader and then quantise again.
2. For static piles and their skirts/contact shadows, use screen-fixed dither (or pile-fixed coordinates); it looks like fine paper grain, not noise. Avoid animating the threshold every frame.
3. For moving flakes/petals, skip or use noise in the sprite's own UV; screen-fixed Bayer on a moving sprite makes the pattern "crawl" across it. Analytical AA/capsule coverage + slightly higher alpha is cleaner.
4. For premultiplied output, choose `k_a` for alpha with the dither, then compute premultiplied colour `round(straight_srgb · k_a/255)` (or dither each channel of the premultiplied result independently); the compositor will add `premul + (1-a_out)·dst` consistently.
5. Dithering can create a visible speckle when alpha is tiny but nonzero: alpha desired 0.002 is a 0/1 pattern with 0.5 % density; with blue noise it reads as a faint haze, with Bayer it can show a grid. Use blue noise for very low alpha; or treat `<0.5/255` as 0 for moving particles.
6. Do not apply gamma correction to alpha. Alpha is coverage, not light. Only RGB encodes are gamma-corrected.

**Gamma summary for edges and thin snow.**
- Across the compositor boundary, assume sRGB-space source-over unless proven otherwise. Then white-on-dark coverage behaves as `a^2.4` linear: `a=0.35` yields only 0.10 linear light instead of 0.35. Thin snow/low-alpha white edges therefore look *thinner and dimmer* on dark desktops than in a linear render. Conversely, dark-on-white shadows behave as `1-(1-a)^2.4`: they look thicker/stronger than planned, so shadow skirts need only small alpha.
- If your own layer draws many translucent flakes over each other, doing that blending in linear light (sRGB render target) produces more natural accumulation (flakes add light rather than sRGB values); if you draw to a UNORM 8-bit target in sRGB, overlaps saturate/lighten differently. Pick one convention per renderer: wgpu's surface format determines whether blending before encoding is linear; the compositor step is separate. Pixel tests on a white and a black window are essential; the formulas above let you predict the result.

---

### 2.9 Cost: fragment shader, vertices, sprite, or CPU

Estimates below are order-of-magnitude engineering estimates, not measured on this hardware. A 1080p layer whose pile covers 15 % of the screen has ~311k pile pixels; 70 ALU per fragment is ~22 M ALU/frame, small compared with full-screen compositing bandwidth.

| feature | best place | cost | notes |
|---|---|---|---|
| continuous pile strip / shared vertices | geometry / lyon / Mesh | 2 verts per column ×2 (top, base) = 4n verts; n≈480/row | replaces 8 px quads; fixed seams |
| slope, depth coordinate, edge AA | vertices + 2–3 ALU fragment | negligible | depth = `y_surface - y`, global |
| horizon angles `α_L, α_R` | CPU per height change | O(n) amortised (~2n stack ops), <0.1 ms per dirty row | zero fragment cost; recompute only when height row changes |
| sky visibility `V`, sun shadow `sunVis`, crest | CPU per column → vertex attributes | O(n), trivial | interpolation across strip |
| curvature/AO fallback, micro cavity | CPU blur or shader LUT | 3 box passes O(n) CPU; 1 texture/LUT lookup in fragment | use for micro only; horizon for silhouette shadows |
| snow base shading + wrap + depth tint + SSS | vertex/fragment | ~15–25 ALU | no texture fetches if palette stops are uniforms |
| micro normals / fBm (2–3 octaves) | fragment or tileable normal LUT | 2 octaves value noise ≈ 20–35 ALU; or 1–2 texture fetches | can bake grain normal tile; no per-frame regen |
| strata bands | fragment 1D noise | ~8–12 ALU or one LUT | only on steep faces |
| lobes | vertex-height bumps (cheap) or baked normal detail | O(1) per bump in CPU update; analytic in shader | optional |
| powder edge feather + loose grains | top edge alpha ramp + 1–4 tiny sprites per 80 px | negligible | loose grains are few sprites |
| contact shadow | one 6 px quad per pile, pre-baked 1D gradient texture | 1 quad | dither its alpha |
| sparkle | fragment grid (1–2 hash + length + smoothstep ≈ 15–25 ALU) **or** 32–64 persistent sprites | tiny; best as sprites | bake 2–3 glint sprites with halo; stable sites |
| falling flake dot | pre-rasterised sprite | 1 textured quad per flake | atlas 32–64 px |
| motion blur / bokeh capsule | fragment SDF (1 segment distance + smoothstep ≈ 15 ALU) or pre-baked streak sprites | fill-rate bound if many large near capsules; keep near layer ≤15 % and cap `R≤9 px` | tiny-skia path: bake 6–8 streak/bokeh sprites, scale alpha |
| sub-pixel flakes | CPU or vertex alpha scaling | negligible | no extra pass |
| petals | sprite atlas: 6 shapes × front/back × 3 blur levels | zero shader; ~36 small sprites | best fit for user-supplied/custom flakes |
| petal translucency/sheen if procedural | fragment ~25–35 ALU | optional; bake instead | only if built-in vector petals |
| dithering | final 8-bit encode: 1 LUT lookup + add/floor | ~3–6 ALU per channel or shared threshold | negligible; static pattern for static piles |
| alpha/gamma compensation | CPU palette constants | zero | choose palette in sRGB space once |

**Where baking wins.**
- If pile heights are static most of the time (rebuilt ≤4 Hz): bake the shaded strip (or a horizontal tile) into a texture at rebuild, keep only glints/loose grains/contact shadow dynamic. On the CPU fallback this avoids re-shading thousands of fragments every frame.
- If the pile is disturbed every frame: per-column horizon+shader strip is still cheap; don't bake per frame.
- Flake sprites: bake the 3-layer flake (skirt/rim/core), bokeh disc, and 4–6 streak lengths into the atlas; pick the nearest length and scale alpha by energy formula. This makes both wgpu and tiny-skia paths fast and identical.
- Petals: always bake front/back/blur variants; user-supplied images limit what can be relit, so pre-processing the atlas (add skirt, light bloom, gradient) when loading the custom image is more general than shader relighting of arbitrary art.

---

## 3. Dead ends and myths

1. **"Snow is white, so draw pure white; blue is just a filter."** Pure-snow albedo is 96–99 % and nearly flat across the visible [S2][S3]; the blue comes from blue skylight in shadows and red absorption over depth [S4][S17]. A blue multiply over everything (or a blue body colour) makes sunlit snow look like glacier ice. Keep lit snow `#F7FAFE`, put blue only in ambient/deep terms.
2. **"Forward scattering means snow has a strong forward specular lobe."** Single ice grains scatter strongly forward (`g≈0.89` [S4][S6]), but multiple scattering makes visible snow BRDF close to Lambertian; the forward peak grows with absorption/wavelength and grazing angles [S5]. A strong directional sheen is wrong; sparkle is separate and sparse.
3. **"Use a 14 px white→blue gradient per quad along its normal."** This is both too shallow physically (e-folding 5–25 cm [S4]) and the source of seams/discontinuities. Use one global depth coordinate, shared vertices, horizon shading. The 14 px ramp isn't a substitute for AO or shadowing either.
4. **"3D displacement, deferred tessellation and triplanar normal maps will fix the look."** Rise of the Tomb Raider [S42], Batman Arkham Origins [S44] and GDC 2023 snow rendering [S43] are 3D geometry/deformation pipelines. They are useful for the "height field is the source of truth" idea, not for a 2D strip.
5. **"Implement Deliot & Belcour / Zirr & Kaplanyan / Chermain glint BRDFs for the sparkles."** These are 3D microfacet-counting algorithms handling pixel footprints and LOD statistics [S37][S38][S39]. In a 2D overlay there is no footprint integration problem; Bowles & Wang's grid/kernel plus persistent twinkle sites [S36] gives stable 1–2 px sparkle with a fraction of the code and no binomial counting.
6. **"Random sparkles per frame = snow glints."** Per-frame pixel noise reads as TV static; the Bowles & Wang talk explicitly rejects sparkles flashing on and off at every frame [S36 notes]. Use stable sites, round kernels with sub-pixel energy scaling, and smooth envelopes. This is also why a shader that computes `hash(floor(t*60))` per pixel is not acceptable.
7. **"Gaussian blur looks like bokeh."** Large defocus discs image the aperture: round with a fairly hard edge, possibly a brighter rim or polygon [S16]. Gaussian blobs read as glow. Use a capsule/disc SDF for large near flakes; reserve Gaussian for tiny soft dots.
8. **"Strict energy conservation always looks best."** It is the correct default, especially for streak dimming, but strict `(r0/R)²` dimming makes near bokeh nearly invisible in an LDR overlay on unknown backgrounds (e.g. 4 px flake to 10 px disc = 0.16×). Use exact conservation for motion streaks and sub-pixel scaling; allow a perceptual exponent for near bokeh and compensate with a faint cool rim.
9. **"Dither every frame with animated noise to hide banding."** Temporal dither is itself a shimmering signal at faint alpha; static piles should use static ordered/blue-noise thresholds. Moving sprites should avoid screen-fixed dither patterns. Dithering only pays off when applied at the final 8-bit quantisation, not before intermediate quantisation.
10. **"Alpha is linear light / gamma-correct alpha."** Alpha is linear coverage, not encoded light; never apply the sRGB transfer function to alpha. RGB and alpha follow different rules: RGB is gamma-encoded, alpha is not [S13][S14].
11. **"White flakes are brighter than any background, like rain."** Garg & Nayar's rain model relies on drops being brighter than the background under overcast sky [S23]. Snowflakes can be darker/transparent silhouettes against a bright sky [S49]; an additive-only or white-only flake fails on light windows. Use the dual-tone skirt.
12. **"Frostbite / Steep / SSX / Trials snow shaders can be copied."** I did not find accessible primary snow-shading write-ups for these titles (the GDC searches returned music/world-building talks); do not invent formulas attributed to them. The verified production sources here are Journey's sand shading [S30–S35], Bowles & Wang's sparkle slides [S36], INSIDE's dithering/AO note [S46], and the 3D deformation talks [S42–S44].
13. **"Kelemen/Wang robust sparkles."** No Kelemen sparkle paper was located; the robust-sparkle follow-up is Wang & Bowles 2016 [S40, via S38 references]. Likewise, the Shadertoy link [S52] was not opened (403), so its code/licence is unverified.
14. **"One shadow-colour formula fits all weather."** The clear-sky blue shadow depends on blue skylight; under a uniformly overcast sky, skylight is much whiter and shadows are near-neutral cool grey. The derivation giving `#66A2EE` assumed Rayleigh + ozone clear sky. Switch to `#BEC8D7` for overcast conditions.

---

## 4. Obscure gems

- **Bowles & Wang's speaker notes, not just the slides.** The 52-slide PPTX contains complete shader code in the notes of slide 46, plus an explicit list of every aliasing failure mode and fix (pointy shape → round kernel; continuous grid scaling → logarithmic 1.3 steps; lookup jitter → centre jitter only; depth-independent view offset → modulus-before-normalise; anisotropy → kernel stretching) [S36]. This is the single most directly reusable sparkle source found.
- **Kljatov's archived snowflake macro-photography article.** Besides the dark-wool background technique, it notes that a bright background shows a snowflake as a **transparent silhouette** by shooting on glass with backlight [S49]. That is the physical justification for the dual-tone flake (bright on dark, cool shadow/silhouette on white).
- **INSIDE's GDC rendering abstract.** It bundles three ideas that fit this project perfectly: lighting authored as separate diffuse, specular and bounce entities; analytic primitive-based AO; and dithering to save subtle artwork from colour-banding [S46]. (The slides weren't fetched; the abstract alone is useful.)
- **Timonen's "Line-Sweep Ambient Obscurance".** A less-cited companion to height-field self-shadowing: linear per-pixel complexity, incrementally inserted occluders, amortised O(1) "largest occluder" queries, occluder radius free [S11]. It legitimises solving the 1D height-field visibility problem with a monotone stack rather than a blur heuristic.
- **MASC snowfall statistics [S24].** Concrete median fall speed (0.53 m/s), size (1.7 mm), aspect ratio (0.71) and orientation (36°) from high-resolution multi-angle photography — much better anchors for flake layers than "1–2 m/s" folklore.
- **Snow100K synthesis recipe [S26].** 5.8k Photoshop base masks, small/medium/large, varied density/shape/trajectory/transparency, 640 px, composited as `a⊙z + y⊙(1−z)`. A reminder that leading synthetic snowfall benchmarks use 2D alpha masks, and a checklist of dimensions to randomise in our sprite atlas.
- **Wikipedia's bokeh lens-aberration note [S16].** A concise explanation of why bokeh discs can be uniform, rim-bright (soap bubble) or centre-bright, and why aperture blades make polygons — exactly the knobs for near snow.
- **The CIE fit paper [S51].** Three analytic fits to the CIE 1931 colour-matching functions, useful if you ever want to compute palette stops from spectral snow albedo + sky models instead of eyeballing them (as done for the shadow stops here).
- **Gorton & Vogelmann's 3.5–4.7× light focusing by conical petal cells [S21].** Explains why translucent petals look more saturated and luminous than a flat diffuse colour, and why backlit petals deserve a separate brighter/saturated transmission term.

---

## 5. Sources

All pages were opened during this research; `[abstract]` means only the abstract/index record was read, `[snippet]` means only a citation, search result or blocked-page reference was available. Colour/arithmetic tagged "derived here" is not a source claim.

**Snow optics and measurements**

- **[S1]** Wiscombe, W. J.; Warren, S. G. (1980). *A Model for the Spectral Albedo of Snow. I: Pure Snow.* J. Atmos. Sci. 37(12), 2712–2733. https://doi.org/10.1175/1520-0469(1980)037%3C2712:AMFTSA%3E2.0.CO;2 — **[abstract]**. Mie + delta-Eddington; one effective grain-size parameter (50–100 µm fine snow); extreme forward anisotropy must be included.
- **[S2]** Wiscombe & Warren (1980). *Part II: Snow Containing Atmospheric Aerosols.* https://doi.org/10.1175/1520-0469(1980)037%3C2734:AMFTSA%3E2.0.CO;2 — **[abstract]**. Pure-snow visible albedo 96–99 %; ppm-level soot lowers it 5–15 %.
- **[S3]** Wuttke, S.; Seckmeyer, G.; König-Langlo, G. (2006). *Measurements of spectral snow albedo at Neumayer, Antarctica.* Ann. Geophys. 24, 7–21. https://angeo.copernicus.org/articles/24/7/2006/ — **[read]**. Spectral albedo 0.95–0.99 UV–visible, max ≈0.99 near 430 nm, high to 800 nm, 0.45–0.75 at 1000 nm; PDF downloaded and read.
- **[S4]** Domine, F.; Albert, M.; Huthwelker, T.; et al. (2008). *Snow physics as relevant to snow photochemistry.* Atmos. Chem. Phys. 8, 171–208. https://acp.copernicus.org/articles/8/171/2008/ — **[read]**. g≈0.8–0.886; scattering ≈1 mm⁻¹ for aged snow; e-folding 5–25 cm (up to 50 cm); density 0.01–0.61 g/cm³, typical 0.2–0.4; layered dry snow; PDF read.
- **[S5]** Dumont, M.; Brissaud, O.; Picard, G.; et al. (2010). *High-accuracy measurements of snow Bidirectional Reflectance Distribution Function at visible and NIR wavelengths – comparison with modelling results.* Atmos. Chem. Phys. 10, 2507–2520. https://acp.copernicus.org/articles/10/2507/2010/ — **[read]**. Visible snow BRDF nearly Lambertian; forward peak grows with wavelength/absorption and grazing geometry; PDF read.
- **[S6]** Marks, A. A.; King, M. D. (2014). *The effect of snow/sea ice type on the response of albedo and light penetration depth (e-folding depth) to increasing black carbon.* The Cryosphere 8, 1625–1638. https://tc.copernicus.org/articles/8/1625/2014/ — **[read]**. Snow-type scattering cross-sections, g=0.89, grain-size ranges, e-folding definition; PDF read.
- **[S7]** Flanner, M. G. et al. (2021). *SNICAR-ADv3: a community tool for modeling spectral snow albedo.* Geosci. Model Dev. 14, 7673–7705. https://gmd.copernicus.org/articles/14/7673/2021/ — **[read]**. Pure snow albedo >0.99 in blue with modern ice refractive indices; non-spherical grains scatter less forward; PDF read.
- **[S8]** Grenfell, T. C.; Maykut, G. A. (1977). *The Optical Properties of Ice and Snow in the Arctic Basin.* J. Glaciol. 18(80), 445–463. https://doi.org/10.3189/S0022143000021122 — **[abstract]**. Spectral albedos 400–1000 nm largest in 400–600 nm, decreasing at longer wavelengths.
- **[S9]** Manninen, T.; Anttila, K.; et al. (2021). *Effect of small-scale snow surface roughness on snow albedo and reflectance.* The Cryosphere 15, 793–820. https://tc.copernicus.org/articles/15/793/2021/ — **[read]**. Surface roughness can reduce total albedo by up to ~0.1 and increases backscatter at large solar zenith angles; PDF read.

**Height-field horizons, AO and compositing/gamma**

- **[S10]** Timonen, V.; Westerholm, J. (2010). *Scalable Height Field Self-Shadowing.* Computer Graphics Forum (Eurographics). https://doi.org/10.1111/j.1467-8659.2009.01642.x — **[abstract]**. Exact horizon per point for azimuthal directions in time linear in field size × directions; 23 fps on 1024², 64 directions, GTX 280.
- **[S11]** Timonen, V. (2013). *Line-Sweep Ambient Obscurance.* Computer Graphics Forum 32(4). https://doi.org/10.1111/cgf.12155 — **[abstract]**. Linear per-pixel obscurance via line sweeps, incremental insertion, amortised O(1) largest-occluder queries, radius-independent runtime.
- **[S12]** W3C (2024). *Compositing and Blending Level 1.* https://www.w3.org/TR/compositing-1/ — **[read]**. Simple alpha compositing: `co = Cs·αs + Cb·αb·(1−αs)`.
- **[S13]** Gritz, L.; d'Eon, E. *The Importance of Being Linear.* GPU Gems 3, Ch. 24. https://developer.nvidia.com/gpugems/gpugems3/part-iv-image-effects/chapter-24-importance-being-linear — **[read]**. sRGB transfer, alpha is linear, linearise before shading/compositing, 8-bit linear storage loses low-light precision and bands.
- **[S14]** Wikipedia. *sRGB.* https://en.wikipedia.org/wiki/SRGB — **[read]**. Exact IEC 61966-2-1 EOTF/OETF piecewise formulas.
- **[S51]** Wyman, C.; Sloan, P.-P.; Shirley, P. (2013). *Simple Analytic Approximations to the CIE XYZ Color Matching Functions.* JCGT 2(2). https://jcgt.org/published/0002/02/01/paper.pdf — **[read]**. Analytic CIE 1931 fits used in the derived shadow-colour calculation.
- **[S50]** Surma (2021). *Ditherpunk — The article I wish I had about monochrome image dithering.* https://surma.dev/things/ditherpunk/ — **[read]**. Noise vs ordered threshold dithering, Bayer matrix levels, threshold-map view.

**Glints, sparkle and glitter**

- **[S36]** Bowles, H.; Wang, B. (2015). *Sparkly but not too sparkly! Anti-aliasing a procedural sparkle effect.* SIGGRAPH 2015 Advances in Real-Time Rendering in Games. Slides: https://advances.realtimerendering.com/s2015/siggraph15_sparkly.pptx ; landing page: https://advances.realtimerendering.com/s2015/index.html — **[read]**. 52 slides + speaker notes with shader code: round kernel, centre-only jitter, jittered 3D grid, log grid levels (1.3), view dependence with modulus-before-normalise, time offset, anisotropy, artists' 1–2 px use, independent of lighting/shadows/indoors.
- **[S37]** Zirr, T.; Kaplanyan, A. S. (2016). *Real-time rendering of procedural multiscale materials.* I3D. https://doi.org/10.1145/2856400.2856409 — **[abstract]**. Stable shading of sub-pixel glints via biscale NDF and multiscale footprint estimation/LOD hierarchy.
- **[S38]** Deliot, T.; Belcour, L. (2023). *Real-Time Rendering of Glinty Appearances using Distributed Binomial Laws on Anisotropic Grids.* HPG. https://arxiv.org/abs/2306.05051 — **[read]**. Binomial glint-count model, Eq. 4, statistics, comparisons with Zirr & Kaplanyan, Chermain, Wang & Bowles; PDF read.
- **[S39]** Chermain, X.; Sauvage, B.; Dischler, J.-M.; Dachsbacher, C. (2020). *Procedural Physically based BRDF for Real-Time Rendering of Glints.* Computer Graphics Forum 39(7). https://doi.org/10.1111/cgf.14141 — **[snippet]** (Crossref metadata; method described in [S38]). Energy-conserving, precomputed-NDF glint BRDF; no GGX, reference method in S38.
- **[S40]** Wang, B.; Bowles, H. (2016). *A robust and flexible real-time sparkle effect.* EGSR 2016 E&I, pp. 49–54. — **[snippet]** (bibliographic reference in [S38]). Follow-up robust procedural sparkle method.
- **[S41]** Jakob, W.; Hašan, M.; Yan, L.-Q.; Lawrence, J.; Ramamoorthi, R.; Marschner, S. (2014). *Discrete stochastic microfacet models.* ACM TOG 33(4). https://doi.org/10.1145/2601097.2601186 — **[snippet]** (described in [S38]). Sparse mirror-like facets; expensive hierarchical search; foundation of glint counting.
- **[S52]** Shadertoy `llsSW8` (linked from S36 notes as the round-kernel sparkle shader). https://www.shadertoy.com/view/llsSW8 — **[snippet]**. Site returned HTTP 403; code and licence not inspected.

**Falling flakes, blur, bokeh and snowfall data**

- **[S22]** Garg, K.; Nayar, S. K. (2006). *Photorealistic Rendering of Rain Streaks.* ACM TOG. PDF: https://www.cs.columbia.edu/CAVE/publications/pdfs/Garg_TOG06.pdf — **[read]**. Streak textures, depth-dependent Gaussian defocus, `α = 2r0/(vT_exp)`, `I_r = (1−α)I_b + αI_streak`; PDF read.
- **[S23]** Garg, K.; Nayar, S. K. (2007). *Vision and Rain.* IJCV. DOI 10.1007/s11263-006-0028-6; PDF: https://www.cs.columbia.edu/CAVE/publications/pdfs/Garg_IJCV07.pdf — **[read]**. Exposure-time integration, motion blur makes fast drops transparent, brightness/background derivation; PDF read.
- **[S15]** Wikipedia. *Circle of confusion.* https://en.wikipedia.org/wiki/Circle_of_confusion — **[read]**. Thin-lens CoC: `c = A|S2−S1|/S2 · f/(S1−f) = |S2−S1|f²/(N·S2·(S1−f))`.
- **[S16]** Wikipedia. *Bokeh.* https://en.wikipedia.org/wiki/Bokeh — **[read]**. Disc images aperture; uniform / edge-bright soap-bubble / centre-bright depending on spherical aberration; polygon with bladed aperture.
- **[S24]** Garrett, T. J.; Fallgatter, C.; Shkurko, K.; Jeter, R. (2012). *Fall speed measurement and high-resolution multi-angle photography of hydrometeors in free fall.* Atmos. Meas. Tech. 5, 2625–2633. https://amt.copernicus.org/articles/5/2625/2012/ — **[read]**. MASC: Dmax 1.7 [1.2,2.4] mm, req 0.65 [0.47,0.90] mm, aspect 0.71 [0.57,0.83], orientation 36° [18,56]°, fall speed 0.53 [0.18,1.03] m/s; graupel 2–4 mm; PDF read.
- **[S25]** Seifert, A.; Siewert, C.; Jakub, F.; von Terzi, L.; Kneifel, S. (2026). *On the geometry of aggregate snowflakes.* arXiv:2601.10608. https://arxiv.org/abs/2601.10608 — **[abstract]**. Most large snowflakes are irregular aggregates, not symmetric dendrites; maximum dimension approximately lognormal; synthetic aggregate statistics.
- **[S26]** Liu, Y.-F.; Jaw, D.-W.; Huang, S.-C.; Hwang, J.-N. (2018). *DesnowNet: Context-Aware Deep Network for Snow Removal.* IEEE TIP 27(6). arXiv:1708.04512. https://arxiv.org/abs/1708.04512 — **[read]**. Snow100K synthesis: `x = a⊙z + y⊙(1−z)`, 5.8k Photoshop base masks (small/medium/large, varied density/shape/trajectories/transparency), 640 px normalised; PDF read.
- **[S27]** Ye, T. et al. (2022). *Towards Real-time High-Definition Image Snow Removal: Efficient Pyramid Network with Asymmetrical Encoder-decoder Architecture.* arXiv:2207.05605. https://arxiv.org/abs/2207.05605 — **[read]**. Snow scenes as snowflake + streak + veiling; formation model Eq. 1; compares CSD, SRRS, Snow100K; PDF read.
- **[S28]** Chen, W.-T. et al. (2021). *ALL Snow Removed: Single Image Desnowing Algorithm Using Hierarchical Dual-tree Complex Wavelet Representation and Contradict Channel Loss.* ICCV 2021. https://doi.org/10.1109/ICCV48922.2021.00416 — **[snippet]**. CSD dataset paper (title/DOI only; per-flake synthesis parameters not verified here).
- **[S29]** Chen, W.-T. et al. (2020). *JSTASR: Joint Size and Transparency-Aware Snow Removal Algorithm Based on Modified Partial Convolution and Veiling Effect Removal.* ECCV 2020. https://doi.org/10.1007/978-3-030-58589-1_45 — **[snippet]**. SRRS dataset paper (title/DOI only; not verified beyond S27's use).

**Game/film production sources**

- **[S30]** Zucconi, A. (2019). *A Journey Into Journey's Sand Shader* (Part 1). https://www.alanzucconi.com/2019/10/08/journey-sand-shader-1/ — **[read]**. Overview, links, GDC talk reference; confirms the layers.
- **[S31]** Zucconi (2019). *Journey Sand Shader: Diffuse Colour* (Part 2). https://www.alanzucconi.com/2019/10/08/journey-sand-shader-2/ — **[read]**. Journey diffuse-contrast code `N.y *= 0.3; saturate(4*dot(N,L))`.
- **[S32]** Zucconi (2019). *Journey Sand Shader: Sand Normal* (Part 3). https://www.alanzucconi.com/2019/10/08/journey-sand-shader-3/ — **[read]**. Gaussian-distributed random unit-vector texture, perturb normal toward it.
- **[S33]** Zucconi (2019). *Journey Sand Shader: Glitter Reflection* (Part 5). https://www.alanzucconi.com/2019/10/08/journey-sand-shader-5/ — **[read]**. Random glint orientations, reflection vs view gating; glints sensitive to tiny misalignment; Caution: the article's code snippet has a confusing threshold/sign convention; use the concept, not the literal snippet.
- **[S34]** Zucconi (2019). *Journey Sand Shader: Ripples* (Part 6). https://www.alanzucconi.com/2019/10/08/journey-sand-shader-6/ — **[read]**. Shallow/steep normal maps blended by dune steepness, procedural normals instead of geometry.
- **[S35]** Edwards, J. *Sand Rendering in Journey.* GDC talk, YouTube `wt2yYnBRD3U`. https://www.youtube.com/watch?v=wt2yYnBRD3U — **[read]** (YouTube metadata only, via oEmbed). Verified title/channel; talk content not watched; formulas above come from Zucconi's notes.
- **[S42]** Barré-Brisebois, C. et al. *Deferred Snow Deformation in Rise of the Tomb Raider.* GPU Pro / book chapter, 2016/2018. https://doi.org/10.1201/b21261-5 — **[abstract]**. Deferred height-field deformation, adaptive tessellation, 4 MB memory; reconstruction during snow pass.
- **[S43]** Surricchio, P. (2023). *Reinventing the Wheel for Snow Rendering.* GDC 2023 Advanced Graphics Summit, Santa Monica Studio. https://gdcvault.com/play/1028844/Advanced-Graphics-Summit-Reinventing-the — **[read]** (metadata only) (title, speaker, overview only). Rewrite of snow displacement; component visual breakdown.
- **[S44]** Barré-Brisebois, C. (2014). *Deformable Snow Rendering in Batman: Arkham Origins.* GDC 2014. https://gdcvault.com/play/1020177/Deformable-Snow-Rendering-in-Batman — **[read]** (metadata only). Deformable snow surface rendering, DX11 tessellation.
- **[S45]** Barré-Brisebois, C. (2011). *Approximating Translucency for a Fast, Cheap and Convincing Subsurface Scattering Look.* GDC 2011, EA Montreal. https://gdcvault.com/play/1014538/Approximating-Translucency-for-a-Fast — **[read]** (metadata only). Production translucency talk reference; slides behind login and not read.
- **[S46]** Gjoel, M.; Svendsen, M. (2016). *Low Complexity, High Fidelity – INSIDE Rendering.* GDC 2016, Playdead. https://gdcvault.com/play/1023002/Low-Complexity-High-Fidelity-INSIDE — **[read]** (metadata/overview only). Separate diffuse/specular/bounce lighting, analytic primitive-based AO, dithering to prevent colour banding.
- **[S47]** Pedersen, L. J. F. (2016). *Temporal Reprojection Anti-Aliasing in INSIDE.* GDC 2016, Playdead. https://gdcvault.com/play/1022970/Temporal-Reprojection-Anti-Aliasing-in — **[read]** (metadata only). 3D TAA in INSIDE; not directly applicable without a reprojection buffer.

**Background, pictures, petals**

- **[S17]** Wikipedia. *Diffuse sky radiation.* https://en.wikipedia.org/wiki/Diffuse_sky_radiation — **[read]**. Atmosphere scatters shorter wavelengths more, so skylight is blue; overcast sky is all diffuse skylight.
- **[S18]** Wikipedia. *Snowflake.* https://en.wikipedia.org/wiki/Snowflake — **[read]**. Snow appears white although made of clear ice because crystal facets scatter light.
- **[S19]** Wikipedia. *Yoshino cherry.* https://en.wikipedia.org/wiki/Yoshino_cherry — **[read]**. Somei-yoshino flowers 3–3.5 cm diameter, five white or pale pink petals, early spring before leaves.
- **[S20]** An, S.; Arakawa, O.; Tanaka, N.; Zhang, S.-H.; Kobayashi, M. (2020). *Effects of blue and red light irradiations on flower colouration in cherry blossom (Prunus × yedoensis 'Somei-yoshino').* Scientia Horticulturae 263, 109093. https://doi.org/10.1016/j.scienta.2019.109093 — **[abstract]**. Pink colour from anthocyanin; blue 450 nm most effective, red also involved; indoor shoots white.
- **[S21]** Gorton, H. L.; Vogelmann, T. C. (1996). *Effects of Epidermal Cell Shape and Pigmentation on Optical Properties of Antirrhinum Petals at Visible and Ultraviolet Wavelengths.* Plant Physiology 112(3), 879–888. https://doi.org/10.1104/pp.112.3.879 — **[abstract]**. Conical epidermal cells focus light 3.5–4.7× into pigmented interiors; 20–50 % UV transmittance at 312 nm; cell shape increases colour saturation.
- **[S48]** Wikipedia. *The Magpie (Monet).* https://en.wikipedia.org/wiki/The_Magpie_(Monet) — **[read]**. Monet's snowscape with blue shadows; one of the first uses of coloured shadows.
- **[S49]** Kljatov, A. (2013, archived 2016). *Snowflake macro photography.* Archived: http://web.archive.org/web/2016/http://chaoticmind75.blogspot.com/2013/08/my-technique-for-snowflakes-shooting.html — **[read]**. Bright flake on dark wool background vs. bright background with transparent snowflake silhouette by backlighting on glass; moved version at https://alexey-kljatov.pixels.com/blogs/2-snowflake-macro-photography.html (accessed via archive).
- **[S53]** Wikimedia Commons, *File:Somei-yoshino (25891754750).jpg*, CC BY 2.0. https://commons.wikimedia.org/wiki/File:Somei-yoshino_(25891754750).jpg — **[read]** (image opened and sampled). Pink cluster photo; source of highlight/body/deep/base petal colours in the table.
- **[S54]** Wikimedia Commons, *File:2024-04-09 18 19 48 A Yoshino Cherry flower along Aquetong Lane … New Jersey.jpg*, CC BY-SA 4.0. https://commons.wikimedia.org/wiki/File:2024-04-09_18_19_48_A_Yoshino_Cherry_flower_along_Aquetong_Lane_in_the_Mountainview_section_of_Ewing_Township,_Mercer_County,_New_Jersey.jpg — **[read]** (image opened and sampled). Single blossom in neutral daylight; confirms near-white blade and faint pink base.
- **[S55]** Wikimedia Commons, *File:Cherry blossoms (Somei Yoshino), Nagai Botanical Garden, April 2026 -1488.jpg*, CC BY-SA 4.0. https://commons.wikimedia.org/wiki/File:Cherry_blossoms_(Somei_Yoshino),_Nagai_Botanical_Garden,_April_2026_-1488.jpg — **[read]** (image opened and sampled). Sunlit/shaded petals against dark background; shaded grey and sunlit white values.

---

### Appendix A — Minimal implementation checklist for the engineer

1. **Geometry:** one strip per pile; top vertex `(x_i, y_base - h_i)`, bottom vertex `(x_i, y_base)`; colours/attrs from F1/F2. Drop per-quad normals and per-quad 14 px gradients.
2. **CPU on height change:** horizons via stack; `V`, `sunVis`, `crest`; recompute only dirty rows. No O(n·w) horizon loops.
3. **Palette constants:** sRGB stops in §2.1 table; convert to linear once for the shader; output via sRGB encode.
4. **Fragment (or vertex):** wrap diffuse, ambient×`V`, sky/deep mix, global depth tint, top-5 px crest glow.
5. **Edge/background robustness:** flake/glint/pile skirt layers and contact shadow from F3; test on `#FFFFFF`, `#000000`, mid-grey, and a white document window next to a dark terminal.
6. **Sparkle:** persistent hash sites on surface, round AA kernel, `sin^8` envelope, wind scaling, pointer-as-light alignment; no per-frame pixel noise.
7. **Flakes:** capsule SDF or pre-baked streak/bokeh sprites; `α_capsule = α0 π r0²/(πR² + 4Ra)`; sub-pixel clamp radius + area alpha; layer table in F5.
8. **Dither:** final 8-bit alpha/RGB only; static Bayer/blue-noise for static elements; none or own-UV noise for moving sprites; mind sRGB-space compositing.
9. **Petals:** pre-baked front/back/blur sprites from measured palette; mauve skirt; tint pile if custom petal atlas is active.
