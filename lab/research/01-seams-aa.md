# 01 — Seams, cracks and antialiasing between adjacent shapes

Scope: why dark/background hairlines appear between abutting polygons; how antialiased polyline/strip renderers avoid them; the best way to draw a filled 1D height field (snow, terrain silhouette, waveform, area chart) with a clean top edge and seam-free depth shading; what `iced` 0.14 / `lyon` expose and what their trackers say; 8-bit banding and dithering.

Labels: **[read]** = I opened and read the source; **[abstract]** = abstract only; **[snippet]** = search-result snippet only. Claims marked "own derivation" or "own numerical test" are not from a cited source. All URLs are in §5.

---

## 1. Top findings (ranked)

### 1. Draw the pile as one analytic height-field fragment shader (best quality on the GPU)

**What.** Stop building column quads. Pass the column heights as a 1-D array (one `f32` per column, e.g. 480 floats for 1920 px at 4 px columns) and draw one quad over each pile's bounding band. In the fragment shader evaluate the surface height `h(x)`, the pixel's vertical gap `g = y − h(x)`, the local slope `m = h′(x)` in physical pixels per physical pixel, and `L = sqrt(1 + m²)`. Then:

```
d_perp = g / L                  // signed perpendicular distance in physical pixels (+ = inside/snow)
coverage = clamp(0.5 + d_perp, 0, 1)     // 1-px-wide linear box-filter ramp, centred on the edge
depth    = max(d_perp, 0)
t        = clamp(depth / 14, 0, 1)
rgb      = mix(white_linear, pale_blue_linear, t)   // interpolate in linear light
out      = vec4(rgb * coverage, coverage)           // premultiplied output
```

This is exact for a locally straight surface and is the only approach here with **one coverage function per pixel**, so there is no surface where two independently antialiased primitives can meet: no wedge gaps, no conflation, no T-junctions, no shading discontinuity. The depth colour follows the surface normal because depth is divided by `L`; the `14 px` contour is parallel to the surface, not a screen-horizontal band.

**Why it matters here.** It removes all three causes at once: (a) the proven wedge gaps from per-segment normal offsets, (b) CPU conflation from blending separately antialiased quads [S1][S2][S4], and (c) the depth-shading jump at every column because each old quad measured depth along its own normal. It also makes the top edge genuinely 1 px antialiased at every slope and every window scale, with no MSAA.

**Expected effect.** Zero dark pixels by construction (there is only one coverage function), continuous depth shading parallel to the surface, exact analytical AA at every window scale, and no per-rebuild geometry allocation beyond a few KB of heights and one draw call per pile. Own numerical validation shows the 1-px linear ramp differs from exact box-filtered coverage by ≤~0.05 alpha on straight slopes; at the snow repose limit (`|m| ≤ 0.7`) the perpendicular correction is exact to within ~1%.

**Implementation details that matter.**
- Do all geometry in **physical pixels** (`fragCoord` in WGSL is physical pixels, origin top-left, y down). At 1.25/1.5/2× scale, heights stay in logical px or are converted once; the formula's slope `m` is scale-invariant, but the 1 px ramp must be 1 **physical** px (NanoVG uses `fringeWidth = 1/ratio`, tessellation tolerance `0.25/ratio`; ImGui uses `_FringeScale = 1/pixel_density`; Mapbox uses `ANTIALIASING = 1/dpr/2`) [S30][S31][S32].
- Get `h` and `m` by manual linear interpolation from the height buffer: `i = floor((x−x0)/Δ)`, `t = frac`, `h = mix(H[i],H[i+1],t)`, `m = (H[i+1]−H[i])/Δ` (both in physical px). Prefer this analytic slope over `fwidth`/`dpdx` (see finding 4).
- Output **premultiplied** linear RGBA and use premultiplied source-over blending. Iced's triangle shaders and blend state are premultiplied [S17][S16][S23].
- Dither alpha/RGB just before 8-bit quantisation if the gradient is long and faint (finding 5). If the target is sRGB (iced selects an sRGB surface by default [S23]), hardware converts linear→sRGB after the fragment shader; dithering RGB therefore needs noise injected in sRGB-encoded space, not raw linear space [S39]. Alpha is linear and can be dithered directly.
- For exact AA at sharp peaks and vertical cliffs, replace the tangent test with a local point-to-segment distance to the piecewise-linear graph (see §2.3); for typical snow slopes (`repose = 0.7`, so `L ≤ 1.22`) the tangent formula is already excellent.

**Cost.** A 1920 px-wide pile with 314 px of height variation is ~0.6 M fragments per frame; the shader is ~15 ALU ops and 1–2 height fetches. At 60 fps that is 36 M fragments/s — trivial for an integrated GPU. Height upload per changed pile is ~2 KB. The cost is engineering, not GPU.

**Effort.** High: requires a custom wgpu primitive via `iced::widget::shader` (or a custom widget), because the public canvas `Frame` cannot submit a shader or a custom mesh [S19][S20][S24]. It works only on the wgpu backend; `iced_tiny_skia` logs "Custom shader primitive is not supported with this renderer" and draws nothing [S23]. Keep the CPU fallback from finding 3.

**Risks.** (a) CPU fallback; (b) very steep pointer trenches make the tangent model wrong (clamp `|m|` or use exact segment SDF / vertical wall segments); (c) `Primitive::Pipeline::new` only receives the target `format`, not a sample count, because iced's main render pass is single-sample — iced's optional triangle MSAA is internal to its triangle pipeline, so a custom primitive gets no MSAA (which is fine here since coverage is analytic); (d) dithering in an sRGB target; (e) a full-screen or large shader widget must remain click-through (the program's default `update`/`mouse_interaction` do nothing) [S24].

**Sources.** [S17][S30][S31][S32][S35][S38][S39][S40]; own derivation/test.

---

### 2. Mesh alternative: one shared-vertex, five-row triangle strip per pile with premultiplied vertex colours

**What.** If a texture-free mesh is preferred, one strip per pile gives the same seam-free result without a fragment shader:

For column `i` at `x_i`, surface height `h_i`, and slope `m_i` (central difference in px/px), define `L_i = sqrt(1 + m_i²)`. Create **five rows** of vertices for every column, all shared between adjacent cells:

| row | y position | perpendicular depth `d` | straight alpha | colour |
|---|---|---|---|---|
| 0 (outer AA edge) | `h_i − 0.5·f·L_i` | `−0.5 f` | `0.0` | white |
| 1 (surface) | `h_i` | `0` | `0.5` | white |
| 2 (inner AA edge) | `h_i + 0.5·f·L_i` | `+0.5 f` | `1.0` | white |
| 3 (shade end) | `h_i + d3_i·L_i` | `d3_i = min(14, d_base_i)` | `1.0` | `shade(d3_i)` |
| 4 (base) | `base_y` | `d_base_i = (base_y − h_i)/L_i` | `1.0` | `shade(min(d3_i,14))` |

Here `f = 1 px` in the working coordinate system (use `1/scale` logical px for a 1-physical-px ramp), and `d_base_i` is the perpendicular depth from the surface to the pile base. `shade(d) = mix(white, pale_blue, clamp(d/14,0,1))` in linear light. Index buffer: for each adjacent column pair and adjacent row pair, two triangles with a consistent winding. **All cells index the same column vertices; no duplicate vertices, no per-cell quads.**

**Why it works.** Coverage is interpolated *within one mesh*, so alpha at the shared surface row is 0.5 on both sides of every column boundary; the outer boundary of the mesh lies on row 0, where alpha is zero, so the hard triangle edge is invisible even with MSAA off. Internal triangle edges share exact vertices, so the top-left fill rule guarantees each pixel is covered exactly once [S10]. There is no second primitive to composite against, hence no conflation. Because depth shading uses `y = h_i + d·L_i`, the `d = 14` contour is parallel to the local surface, and shared vertices carry identical colours, so there is no shading seam. The outer feather band is 1 perpendicular px wide at every slope (vertical thickness `f·L_i`).

**Cost.** For 480 columns: 2,400 vertices × 24 B = 57.6 KB, 3,832 triangles / 11,496 `u32` indices = 46 KB → ~104 KB per pile, compared with ~57 KB for the current quads. Four piles ≈ 15k triangles and ~0.4 MB of buffers if rebuilt every frame while disturbed; trivial for the GPU. Vertex colours are `f32` linear RGBA in iced, so no banding from vertex storage itself.

**Important correctness details.**
- Use **premultiplied interpolation**. In iced's `SolidVertex2D` path the solid triangle shader premultiplies in the vertex shader before interpolation, so pass straight linear RGBA [S17][S20]. In a custom shader, premultiply in the vertex stage or interpolate premultiplied varyings; interpolating straight RGBA and multiplying by alpha later produces dark fringes when both colour and alpha change [S35].
- `m_i` should be the averaged slope at the column (e.g. `0.5·(m_left + m_right)`), not each segment's own slope. This is the mesh analogue of shared mitred normals: every vertex gets one offset and one colour used by both neighbouring cells. Lateral offset along differing segment normals is precisely what opened the wedge gaps; here the "offset" is vertical and shared [S33][S30][S31].
- For very steep segments `L_i` becomes huge and row 0 flies far upward; clamp `L_i` (e.g. to 4–8) or, for a true vertical cliff, emit two vertices at the same `x` to represent the wall. With `repose = 0.7`, normal piles have `L_i ∈ [1.0, 1.22]`, so this only affects pointer-cut trenches/window edges.
- A column with `h_i = 0` has `base = h_i`; rows 0–2 straddle the base and can create a tiny cap at the pile end. Skip all-zero end columns or clip at the pile base.
- **Ends and base also need care.** The strip's left/right ends are hard vertical mesh boundaries. Where snow sits against a window's left/right edge with nonzero height, add a 1-physical-px horizontal feather column (alpha 0 at `x − 0.5f`, alpha 1 at `x + 0.5f`) or let the pile run past the window edge and clip; the bottom row should lie on an integer physical `y` (window top edge / screen bottom) or extend below the clip so its hard edge is hidden. The same applies to the fragment-shader and CPU-image options: the pile base is intentionally clipped at the window edge, and the only analytic edge is the visible snow surface plus any exposed vertical end faces.
- No dithering is available inside iced's `SolidVertex2D` shader; for a 14 px opaque white→blue ramp this is fine, but long faint alpha fades would need the CPU image or custom shader.

**Iced feasibility.** `iced_graphics::Mesh::Solid { buffers, transformation, clip_bounds }` with `SolidVertex2D { position: [f32;2], color }` exists and is drawn by `iced_wgpu` [S20]. However, `canvas::Frame` has no mesh method, there is no `mesh` widget in iced 0.13/0.14, and `iced_tiny_skia`'s `draw_mesh` is a warning no-op [S19][S21]. So this needs a custom wgpu primitive (shader widget) on GPU and the CPU image fallback on tiny-skia.

**Expected effect.** Same seam-free silhouette and normal-correct depth shading as finding 1, with no texture sampled in the fragment stage; coverage and shading are exact at columns and linearly interpolated between them. At snow's normal slopes (4 px columns, `|m| ≤ 0.7`) the interpolation error is visually negligible; sharp peaks and pointer-cut cliffs will be slightly softer/less exact than the per-pixel shader.

**Effort.** Medium–high: custom wgpu pipeline plus vertex/index buffers (simpler than finding 1's height texture, but still outside the public canvas); plus the CPU fallback from finding 3. If a custom mesh widget is used instead of a shader primitive, it still needs wgpu-specific code and a tiny-skia fallback.

**Risks.** Hard mesh ends/base (see bullets above), steep-slope `L` blow-up (clamp/add walls), no per-pixel dithering, vertex-colour interpolation across the quad diagonal is only approximately linear for depth contours, and vertex buffers must be rebuilt/uploaded when heights change (~100 KB/pile; cheap at 4 Hz, ~24 MB/s for four piles at 60 fps).

**Sources.** [S10][S17][S20][S30][S31][S33][S35]; own derivation.

---

### 3. The portable public-canvas route: CPU-rasterise each pile band into ONE RGBA8 image, draw with `canvas::Image` (Nearest + snapped)

**What.** In `iced` 0.14 the only public-canvas primitive with full per-pixel control on **both** backends is a raster image. Rasterise each pile's bounding band on the CPU into one **straight-alpha sRGB RGBA8** buffer using the exact same height-field formulas as finding 1 (pixel centres at `(px+0.5, py+0.5)` in physical pixels; `coverage = clamp(0.5 + g/L, 0, 1)`; `depth = max(g,0)/L`; shade white→pale blue; convert linear→sRGB; dither; write straight RGBA). Draw it with:

```rust
canvas::Image::new(handle)
    .filter_method(image::FilterMethod::Nearest)
    .snap(true)
```

positioned so one image pixel maps to one physical pixel (`bounds = physical_rect / scale`).

**Why it matters here.** There is no shared edge between shapes at all: the entire pile band is a single alpha mask with shading and coverage already resolved. It therefore has no wedge gaps, no conflation, no T-junctions and no GPU-vs-CPU AA difference — tiny-skia and wgpu display the same pixels. It fits the existing rebuild cadence (piles already rebuild at most 4×/s, every frame only while disturbed), needs no new wgpu pipeline, and works with iced's layering: canvas images are drawn after all canvas shapes, and images keep insertion order, so pile image → flake images → glint images is natural [S25].

**Expected effect.** Pixel-identical seam-free output on wgpu and tiny-skia (same CPU buffer, same analytic coverage, same dither), normal-correct depth shading, and full control over dithering and edge exactness. The cost is CPU raster time and texture upload rather than shader complexity.

**Effort.** Medium: write a simple per-pixel CPU loop using the finding-1 formulas, wire `image::Handle::from_rgba`, keep an image cache per pile, and handle scale/physical-pixel bounds. No new GPU pipeline and no unsafe/backend-specific code.

**Cost.** At 1920×314 physical px, ~0.6 M pixels per pile rasterised per rebuild: ~2.4 M pixels/s at 4 Hz (negligible), ~36 M pixels/s if every frame during a disturbance (a simple per-pixel loop, likely a few ms/frame in Rust; consider updating only changed column tiles while disturbed). Upload is ~2.4 MB per full rebuild (scale 1). At 2× scale, 3840×628 ≈ 9.6 MB per rebuild.

**Risks / constraints (all verified from source).**
- **Image atlas limit.** `iced_wgpu` uses a 2048×2048 texture array atlas; images larger than this are split into fragments across layers (`Entry::Fragmented`), each drawn as a separate tile instance with its own rounded-box SDF edge [S27]. Pixel-aligned tiles should be seam-free (edge pixels have coverage 1), but test on 4K/2× displays; alternatively pre-split the pile into ≤1024-px-wide images whose borders fall on physical pixel boundaries.
- **Straight-alpha bilinear halo.** Iced image textures are straight-alpha RGBA8 sampled through a bilinear sampler when `FilterMethod::Linear` is used, then blended with `SrcAlpha` [S28]. With `Nearest` at 1:1 no interpolation occurs; if you ever use `Linear`, pad/dilate transparent pixels' RGB with the nearest snow colour, never black. (Also note `canvas::Image` order vs shapes: all images render after all shapes, iced issue #3017 [S29].)
- **tiny-skia parity.** Issue #3554 lists tiny-skia issues including images off the pixel grid and snap being ignored in some paths [S29]; aligns/verify your image bounds at scale 1.25/1.5. `snap(true)` helps on wgpu.
- **CPU colour quirk to test.** In `iced_tiny_skia` 0.14.0's `into_paint`, solid and gradient stop colours are passed to tiny-skia as `(b, g, r, a)` while `tiny_skia::Color::from_rgba` takes `(r, g, b, a)` [S22]. That looks like a red/blue swap on the CPU backend; white snow is unaffected but pale-blue shading would be. Verify empirically before relying on blue CPU shading (images bypass this path).

**Sources.** [S19][S20][S21][S22][S23][S25][S26][S27][S28][S29][S39].

---

### 4. Use the slope-normalised perpendicular distance, not `fwidth`; validate at peaks and cliffs

**What.** A vertical signed gap `g = y − h(x)` becomes perpendicular distance via `d_perp = g / sqrt(1 + m²)`. Reasons, with a numerical validation I ran against 48×48/64×64 supersampling of the actual region `y ≥ h(x)` (box filter over each pixel; `m = h′(x)` at the pixel centre; all errors are absolute alpha error in 0..1):

| surface | max error, length-normalised `L = √(1+m²)` | max error, `L1 = 1+|m|` (what `fwidth(g)` gives) |
|---|---|---|
| straight line slope 0.5 | 0.035 | 0.112 |
| straight line slope 1.0 | 0.048 | 0.129 |
| straight line slope 2.0 | 0.035 | 0.113 |
| straight line slope 8.0 | 0.003 | 0.028 |
| sine, max slope 1.5 | 0.042 | 0.139 |
| sine, max slope 4.5 | 0.048 | 0.140 |
| sine with curvature, max slope 4 | 0.148 | 0.205 |
| V-shaped peak, slopes ±1 | 0.258 | 0.258 |
| V-shaped peak, slopes ±3 | 0.419 | 0.419 |

The straight-line residual (~0.05) is because a 1-D linear ramp is only an approximation to the exact square-pixel area of a diagonal half-plane, not an error in `L`. The important results: **`fwidth` is an L1 norm** (`|∂g/∂x| + |∂g/∂y| = |m| + 1`), which overestimates the gradient magnitude by up to √2 at 45°, narrowing the AA band and raising the error from ~0.05 to ~0.13 alpha. If no analytic slope is available, use `L = length(vec2(dFdx(g), dFdy(g)))` (WGSL `dpdx/dpdy`), not `fwidth(g)`. Even for a true signed distance `d` (`|∇d| = 1`) diagonal edges have `fwidth(d) = |∂d/∂x| + |∂d/∂y| ∈ [1 px, √2 px]`, so `fwidth(d)` gives a band varying from 1 px to 0.71 px with edge orientation; `length(vec2(dFdx(d), dFdy(d))) ≈ 1 px` for every orientation, giving `coverage = clamp(0.5 + d / max(length(vec2(dFdx(d), dFdy(d))), ε), 0, 1)`.

**Where `d_perp = g / L` breaks down.**
1. **High curvature relative to a pixel** (radius of curvature ≲ 1 px; rows "sine with curvature" above). Error ∝ curvature × depth.
2. **Sharp peaks/valleys.** The tangent line treats the boundary as an infinite line; the true closest point is the corner vertex, which rounds the tip over ~1 px. The V-peak rows above show error up to 0.42 alpha for a 3:1 peak.
3. **Vertical cliffs, duplicated x, overhangs.** `m → ∞`, `L → ∞`; every finite vertical gap maps to `d_perp → 0`, so the top stays white down the wall and horizontal AA is missing. A vertical wall is not a graph `y = h(x)`.
4. **Piecewise-linear columns.** `m` jumps at every 4 px column boundary. Sampling `m` analytically per cell still gives continuous coverage because `h` is continuous, but depth contours kink at columns. Smoothing the heights (monotone cubic) or using exact segment distance removes kinks.
5. **Anisotropic scaling / mixed units.** `g` and `m·Δx` must be in the same units; `L` is invariant under uniform scale but not under different x/y scales.
6. **MSAA samples.** The formula gives coverage at a pixel centre; it does not give per-sample coverage under MSAA without evaluating at each sample.

**Exact local segment SDF (optional upgrade).** For a piecewise-linear height graph, the pixel is inside iff `y ≥ h(x)`. Compute the unsigned distance to the boundary as the minimum point-to-segment distance over the segment containing `x` and its immediate neighbours (plus vertical wall segments where `x_i = x_{i+1}`), using the standard segment-distance formula (IQ's `sdgSegment`: project `p−a` onto `b−a`, clamp to `[0,1]`, take `|q|`, and its gradient is `q/|q|`) [S36]. Then `d_signed = inside ? +dist : −dist`, `coverage = clamp(0.5 + d_signed, 0, 1)` (1 px box). Because only segments within ~0.5 px of the pixel can affect 8-bit alpha, checking the local cell and its neighbours is enough; this rounds peaks correctly and handles cliffs if the wall is a segment. It costs ~2–3 segment evaluations for edge-band pixels only. Use the tangent formula for depth shading away from walls.

**Why it matters here.** It is the difference between a top edge that gets thinner and noisier on steep slopes (and misses the horizontal AA of vertical cut faces) and one whose AA width matches the renderer's own AA quality at every angle. The `fwidth` L1 trap is common in shader code copied from SDF tutorials; using `length(gradient)` or the analytic `L` is a one-line fix.

**Expected effect.** For straight slopes, coverage error drops from ~0.13 alpha (L1) to ≤0.05 (length-normalised); on typical snow slopes the remaining error is below 2/255. The optional segment SDF makes peaks and cliffs exact at the cost of a few extra ALU ops for boundary pixels.

**Effort.** Low: one `sqrt` and one division per fragment in the shader/CPU loop; `L` can be stored per column or computed analytically. Optional exact segment SDF is medium (a few extra point-segment tests).

**Risks.** Curvature and sharp peaks (see numbered list), vertical cliffs where `y = h(x)` is not a function, column-boundary slope kinks, and unit mistakes when x/y use different scales. Do not use `fwidth(g)` on the raw vertical gap.

**Sources.** [S32][S36] (Mapbox uses `fwidth(dist)` on an already-normalised centreline distance; IQ's SDF/gradient primitives); own derivation and numerical test.

---

### 5. Dither before 8-bit quantisation; iced's gradient noise is only ±0.3 LSB and the CPU backend has none

**What.** A linear alpha ramp from 0 to `α_max` over `L` px has only `round(255·α_max)` distinct 8-bit values, so the average plateau width is `L / (255·α_max)` px. Example: `α_max = 0.2` over 200 px → 51 levels → ~3.9 px per band. A full 0.6 M-px pile image on a transparent surface is displayed against an arbitrary background, so any banding in alpha is amplified by the background contrast.

**Recipe.**
- **Interleaved Gradient Noise (IGN)**, one hash and two multiply-adds, no texture:
  `IGN(x,y) = fract(52.9829189 * fract(0.06711056*x + 0.00583715*y))` [S38], with pixel coordinates (or `gl_FragCoord.xy` in physical pixels).
- **Triangular noise** is better than uniform for quantization: two independent uniform hashes summed give a triangular PDF; Mikkel Gjøl's shader uses `floor(signal + hash1 + hash2 − 0.5)` (triangular in `[-0.5, 1.5)` LSB for floor quantisation), and his hindsight note says GPUs round, so for round-to-nearest use a range of `[-1, 1]` LSB [S39]. Bart Wronski confirms triangular noise removes the residual bands without the clumping/over-noise of wider uniform noise [S38]. Uniform `[-0.5, 0.5)` LSB is the minimum acceptable; triangular ±1 LSB gives more uniform noise in low-error regions ("noise modulation") [S39].
- **Blue noise** (precomputed 64×64/128×128 tile, CC0 textures available from Christoph Peters, resolutions 16²–1024², tileable) gives high-frequency isotropic noise with no low-frequency clumps [S38][S40]. `noise = blue_noise[(x & 63) + (y & 63)*64]`; triangular blue noise is the nicest but white IGN/triangular is already much better than none.
- **Dither the right quantity, in the right space.** Quantise `floor(255·v + dither + 0.5)` in the space being quantised: alpha is linear, so dither alpha directly. RGB written to an sRGB target is sRGB-encoded before 8-bit quantisation, so add the noise in sRGB space (encode linear → add noise/255 → decode back to linear → output to sRGB target), otherwise the effective dither amplitude varies by ~12× between dark and bright pixels [S39]. For a CPU image, compute sRGB 8-bit directly and dither there.
- **Premultiplied caveat.** If the output is premultiplied, dither alpha *before* forming `rgb*alpha`, or dither the final premultiplied channels if the compositor consumes them directly.

**What iced already does.**
- `iced_wgpu`'s gradient fragment shader computes a gradient in premultiplied linear space and then adds `mix(−0.3/255, +0.3/255, random(raw_position))` to all four channels, where `random = fract(sin(dot(p, vec2(12.9898, 78.233))) * 43758.5453)` [S16]. That is only ±0.3 LSB of white-noise hash (less than the ±0.5 LSB needed for unbiased rounding) and it is applied to the linear premultiplied colour, not to sRGB-encoded RGB.
- The same shader interpolates with `smoothstep(curr_offset, next_offset, t)`, not linear `t` [S16]. Every gradient stop therefore has zero slope on both sides: the white→pale-blue ramp flattens at white and at blue, and the alpha feather becomes an S-curve, not a linear 1-px coverage ramp. This is independent of seams but affects the look of the current per-quad gradients.
- `iced_tiny_skia` has no gradient dithering: its blitter contains `// TODO: ignore when dither_rate is non-zero` [S22a]. So the CPU and GPU renderers disagree on banding even before gamma differences.
- The target surface is sRGB when available [S23], so the shader's linear-space noise is not an exact LSB dither.

**Why it matters here.** Snow is white over an arbitrary desktop; the top feather is only ~1 px, but pale-blue depth shading over 14 px and any faint snow glow are exactly the slow, low-contrast gradients where 8-bit plateaus become visible. On the CPU fallback there is no gradient dithering at all [S22a].

**Expected effect.** Banding in the 14 px depth ramp and any faint alpha falloff is replaced by imperceptible high-frequency noise at a cost of ~5 ALU ops or one small texture fetch per pixel.

**Cost.** IGN: ~5 ALU ops per pixel, no memory. 64×64 blue-noise tile: 1 texture fetch + 1 add. Both negligible.

**Effort.** Low: one line added to the fragment shader and to the CPU image loop; optional 64×64 CC0 blue-noise PNG if IGN is not clean enough.

**Risks.** Dithering in the wrong colour space (linear vs sRGB) under- or over-dithers; adding grain after 8-bit quantisation does nothing; dithering premultiplied channels after multiplying by alpha moves the noise level with coverage; temporal dithering changes are unnecessary here and can shimmer if the piles are static (use a fixed spatial pattern).

**Sources.** [S16][S22a][S38][S39][S40][S41].

---

### 6. Premultiply before interpolation; respect iced's half-float/smoothstep gradient pipeline

**What.** Interpolating straight (unpremultiplied) RGBA and multiplying by alpha afterwards is not equivalent to interpolating premultiplied pixels. IQ's derivation for linear interpolation at factor `x` gives the error

`e = x(1−x)·(c1·a2 + a1·c2 − a1·c1 − a2·c2)`

which peaks at `x = 0.5`, vanishes when either colour or alpha is constant, and manifests as the familiar dark fringe when a coloured opaque pixel fades to transparent black [S35]. In vertex-colour strips (finding 2), "transparent black" happens whenever the outer AA row has `alpha = 0` with a non-white RGB; premultiplying in the vertex stage removes the error exactly.

**Iced specifics (0.14.0).**
- `SolidVertex2D.color` is documented as **linear** RGBA; the solid triangle shader does `out.color = premultiply(input.color)` in the vertex shader, so GPU interpolation is premultiplied and linear-to-linear [S17][S20]. Blending is `PREMULTIPLIED_ALPHA_BLENDING` [S23].
- `GradientVertex2D` carries one packed gradient shared by all vertices of a fill; the gradient shader unpacks stops already premultiplied (`unpack_color` calls `premultiply`) and mixes them linearly, with the smoothstep/noise quirks above [S16]. `Gradient::Linear` has at most **8 stops**; colours and offsets are packed to `f16` [S18].
- **Half-float stops are not the banding culprit.** f16 has an 11-bit significand: spacing is 2⁻¹¹ ≈ 0.00049 in [0.5,1) and 2⁻¹² ≈ 0.00024 in [0.25,0.5). For a 14 px ramp, a worst-case offset error of ~0.0005 is ~0.007 px; colour error is <0.5 of an 8-bit step over most of the range. The 8-bit output and linear interpolation error dominate [S18][S38][S39].
- **Images are straight-alpha.** `iced_wgpu`'s image shader samples an sRGB texture and multiplies only alpha by the blend equation (`SrcAlpha, OneMinusSrcAlpha`); the texture atlas is `Rgba8UnormSrgb` [S28]. So CPU rasterised images must be **straight-alpha sRGB**; use nearest 1:1 or pad edge colours to avoid bilinear dark halos.
- **Gradient edge case:** `Gradient::Linear::pack` quantises offsets and colours to f16; `Gradient::Linear` silently ignores stops beyond the 8th and offsets outside 0..1 [S18].

**Why it matters here.** The current per-quad feather starts at alpha 0; if the transparent end carries any colour other than the adjacent snow colour, a straight-alpha interpolation makes a dark or tinted hairline even with watertight geometry. Shared-vertex strips, shader output and image textures each have their own alpha convention in iced, and mixing them up produces exactly the bug class we are eliminating.

**Expected effect.** No dark fringe from colour interpolation, visible seams gone, and CPU/GPU colour parity improved; gradient f16 packing and smoothstep explain subtle look differences between the current wgpu and tiny-skia paths without being seam causes.

**Effort.** Low–medium: premultiply in the shader before varyings (or rely on iced's `SolidVertex2D` solid shader); provide straight-alpha sRGB pixels for images; if retaining gradients, be aware that iced applies `smoothstep` between stops rather than linear interpolation.

**Risks.** Double-premultiplying colours when using `SolidVertex2D` (iced premultiplies again in the vertex shader, so pass straight linear RGBA there); bilinear filtering of straight-alpha images without colour padding; relying on iced gradient stops for exact coverage (smoothstep changes the AA profile); the tiny-skia BGR order quirk noted in finding 3.

**Sources.** [S16][S17][S18][S20][S23][S28][S35].

---

### 7. If you keep separate vector fills in the canvas, snap shared borders to physical pixels and merge where possible — but know what this can and cannot fix

**What actually causes the remaining dark pixels with separate fills.** Conflation: for two adjacent shapes covering a pixel with `a` and `b` (a+b = 1 for two opaque shapes), compositing them one after the other leaves background weight

`(1−a)(1−b)`, which is 0.25 at `a = b = 0.5` and 0.24 for the Kilgard–Bolz 40/60 example [S1][S2].

More generally, for `n` abutting pieces each covering `1/n` of a pixel, background survives with weight `(1−1/n)^n → 1/e ≈ 0.368` [own derivation from S2]. That is the exact "dark hairline on a dark desktop" signature even when geometry is watertight. Skia engineers state plainly: coverage and alpha are kept separate inside one primitive but conflated when written to the destination, so overlapping or abutting primitives exhibit conflation; MSAA is the exception because coverage stays in samples until resolve [S2]. Kilgard & Bolz list Cairo, Skia, Qt, OpenVG and Direct2D as exhibiting conflation; Flash avoids it because the player knows which edges are shared and uses stencil-then-cover [S1]. Ganacim et al. show the same for Cairo, Adobe Reader and Quartz on exactly abutting triangles [S4]. tiny-skia is a Skia port: every `Frame::fill` is a separate primitive and `into_paint` sets `anti_alias: true` [S22].

**Why pixel-snapping the column borders works for vertical edges.** If a shared vertical border lies exactly on a physical pixel boundary, each quad's analytic rasteriser assigns coverage 1.0 to the pixels on its side and 0.0 to the other side; there is no partial pixel shared by two blends, so `(1−1)(1−0) = 0` and no conflation. This is consistent with the reported fix: sharing corners + snapped column borders removes every dark pixel. It only works when the shared edge is axis-aligned and pixel-aligned. For a sloped top edge the AA is inside the feather strip, not at the vertical border.

**Canonical fixes for separate fills, in order of quality.**
1. **One primitive for the whole union** (one `Path` per pile with all cells as one fill, one mesh, or one image/shader). Within one path the rasteriser computes coverage once; Skia keeps coverage separate from alpha for the single primitive [S2]. On tiny-skia one `Path` fill is one analytic-AA pass; on wgpu one `Path` is one lyon-tessellated mesh. This kills conflation but not per-quad shading discontinuities unless the single path is coupled with the height-field shader/image. Note: the current canvas has no per-vertex colour for a path; a single fill gets one solid colour or one linear gradient only.
2. **Pixel-snap vertical borders** in physical pixels (`x_phys = round(x_logical·scale)`; then convert back). Also snap the pile's left/right ends. This is cheap and eliminates conflation on column boundaries; do not snap the sloped top edge itself (it would create jaggies/jitter).
3. **Do not overlap translucent feathered quads.** Overlap hides a geometric crack only for opaque pixels. Where two feathered edges overlap with coverages `a` and `b`, compositing both gives `a + b − ab` instead of `max(a,b)`; two 0.5 values become 0.75 (a visible bright/tinted ridge along every column). Ruffle's "standard advice" to overlap paths applies to opaque SVG fills; Flash content is authored with exactly shared edges precisely because overlap is not free [S8].
4. **MSAA** (not enabled here) keeps coverage per sample and avoids conflation for abutting geometry in the same sample buffer, but has quantised coverage (4× → only 5 alpha levels), costs 4× attachments, and iced has had canvas-MSAA bugs (#1159, old #1352 2048-px panic) [S2][S29]. It is not a fix for shading continuity, and none of the schemes above need it.

**Why it matters here.** This is the minimal-risk patch that matches the reproduced fix (shared corners, depth straight down, column borders snapped to whole pixels). It explains which part of the bug each change cures: shared corners cure the wedge gaps; pixel-snapped vertical borders cure CPU conflation; measuring depth perpendicular (vertical gap divided by `L`/cosine of slope) cures shading jumps across columns, but separate quads still cannot represent a single continuous height field's depth contours exactly at sloped ends.

**Expected effect.** Every dark pixel disappears on both renderers as long as column borders and ends are pixel-aligned and no translucent overlap is introduced. Shading is continuous at vertical borders if the depth at the border is identical from both sides. Residual visual cost: gradients still cannot place a 14-px contour parallel to every segment without per-quad normals, which reintroduces small shading direction changes at joints; top-edge feather is only 1.6 px and needs to be specified in physical pixels or it doubles/halves at 1.25/1.5/2× scale.

**Effort.** Low: snap column x positions to physical pixels, share `h_i` and base `y`, build one path per pile where a single colour/gradient suffices, or keep per-column fills only if their borders are pixel-aligned. Medium if you also want exact perpendicular depth across slopes.

**Risks.** Fractional scaling (snap in physical, not logical pixels); sloped edges are still not pixel-aligned and if you ever merge quads into one path with one gradient, shading becomes screen-space; per-fill anti-aliasing on tiny-skia conflates at any non-pixel-aligned shared boundary (e.g. diagonal sub-column splits); translucent overlap creates bright ridges; `FillOptions` tolerance and transforms must be consistent.

**Sources.** [S1][S2][S3][S4][S5][S6][S7][S8][S9][S22][S29].

---

### 8. `iced` 0.14 / `lyon` public-API map and tracker findings (what you can and cannot call)

**Canvas `Frame`** (`iced_graphics::geometry::Frame`, re-exported as `canvas::Frame`) exposes only `fill`, `fill_rectangle`, `stroke`, `stroke_rectangle`, `fill_text`, `draw_image`, `draw_svg`, transforms and clips [S19]. **There is no `fill_mesh`, no `draw_mesh`, no per-vertex colour path, and no `mesh` widget in iced 0.13 or 0.14** (docs.rs search and source) [S19].

**`iced_graphics::mesh`** exists: `Mesh::Solid { buffers: Indexed<SolidVertex2D>, transformation, clip_bounds }` and `Mesh::Gradient { ... GradientVertex2D ... }`; `SolidVertex2D` has `position: [f32;2]` and `color` (linear RGBA), so it is exactly what the strip in finding 2 needs. `iced_wgpu` has triangle pipelines for both and blends premultiplied [S20][S23]. But:
- Nothing in the public canvas/widget API emits a `Mesh`. A custom widget whose draw method calls `mesh::Renderer::draw_mesh` is possible on wgpu (iced's fallback `Renderer` implements `mesh::Renderer`), but it would need conditional handling of the CPU backend.
- `iced_tiny_skia` implements `draw_mesh` as `log::warn!("iced_tiny_skia does not support drawing meshes")` and drops it [S21]. Issue #3554 lists "Meshes not drawn: Geometry example is broken" among still-applicable tiny-skia issues [S29].
- `Mesh::Gradient`'s per-vertex data is a `gradient::Packed` value, not a per-vertex colour; it cannot replace `Mesh::Solid` for depth shading.

**`iced::widget::shader`** gives a full custom wgpu pipeline (`Program → Primitive` with `Pipeline::new(device, queue, format)`, `prepare`, `draw(render_pass)`); but it is wgpu-only. In iced's fallback renderer, `draw_primitive` logs "Custom shader primitive is not supported with this renderer" when the secondary (tiny-skia) backend is active [S23][S24]. iced chooses the backend at startup: `ICED_BACKEND` env var if set, else wgpu then tiny-skia fallback [S23].

**Layering (useful for a hybrid design).** `iced_wgpu`'s layer draws categories in this order: quads (1), triangles/canvas fills (2), custom primitives (3), images (4), text (5). `iced_tiny_skia` draws quads, primitives, images, text [S25]. Therefore a pile rendered as a shader primitive (3) draws **after** any canvas triangle fills and **before** canvas flake/glint images (4): flakes stay on top automatically. A pile rendered as a canvas image sits in the image list and keeps its insertion order before the flake images. The known issue that images always draw on top of shapes (#3017) is this category ordering [S29].

**Tracker search (`iced`, `lyon`).** I found **no open iced issue specifically about seams/conflation between adjacent canvas fills**. Relevant issues found:
- `iced#3554` (Nov 2026): roundup of tiny-skia bugs/parity issues, including canvas geometry origin, fractional-pixel image/clip issues, snap ignored, and meshes not drawn [S29].
- `iced#1159` (2021): canvas broken with wgpu antialiasing enabled; `iced#834`: wgpu canvas arcs AA worse than glow; `iced#1946`: stroke paths offset 0.5 px; `iced#2976` (2025): arc/circle stroke has a break on wgpu (tiny-skia unaffected) — the last is a lyon stroke tessellation artifact [S29].
- lyon: `#185` "Anti-aliasing" — lyon explicitly does not render or implement AA; it would need to emit contour strips/normals [S11]. `#271` "New tessellator": the planned trapezoidal tessellator must avoid **cracks at T-junctions between trapezoids** ("pathfinder doesn't attempt to handle that yet") [S12]. `#537`: missing triangle at a curve/line join depending on tolerance [S13]. `#847`: miter limit differs from SVG renderers [S14].
- `lyon` tile defaults: `FillOptions::DEFAULT_TOLERANCE = 0.1` logical px, which iced_wgpu uses unchanged for canvas fills [S15][S26]. `FillTessellator` halves this threshold to 0.05 for merging nearby vertices (lyon source, `crates/tessellation/src/fill.rs`) [S15]. For straight polylines this is irrelevant; for curved snow silhouettes it means up to 0.1 logical px (0.2 physical px at 2×) chord error. Scale tolerance with the window scale factor if you tessellate curves, and flatten once into a shared polyline if separate fills must agree.

**Practical conclusion.** On wgpu, the cleanest routes are (a) a custom shader primitive for the height field, or (b) a custom widget emitting `Mesh::Solid` for the strip. Neither works on tiny-skia. The only canvas-native route that works identically on both is the CPU-rasterised pile image (finding 3), or keeping pixel-snapped, single-path vector fills (finding 7) with the shading limitations that implies.

**Expected effect.** Sets the implementation envelope: the fragment-shader height field and shared-vertex strip cannot be implemented purely with `canvas::Frame` methods; attempting `Mesh` in a canvas program will compile against `iced_graphics` but silently disappear on the CPU fallback (`draw_mesh` warning) and showing nothing is worse than the current seams. A hybrid design must explicitly cover both backends.

**Effort.** Low to map (this section); medium to high to implement a custom wgpu primitive (shader or mesh) plus a CPU image/path fallback.

**Risks.** Backend mismatch on fallback machines; image atlas fragmentation >2048 px; tiny-skia pixel-grid/snap parity issues; rising maintenance against iced's evolving private-ish geometry APIs (the `mesh` renderer trait is public but unused by public widgets); iced/lyon stroke and tessellation bugs (#2976, lyon #537/#847) if the fallback uses strokes.

**Sources.** [S11]–[S29].

---

## 2. Details

### 2.1 Taxonomy of hairlines: recognition table

| Mechanism | How to recognise it | Canonical fix |
|---|---|---|
| **Per-segment normal offsets at joints** | Hairlines only at convex kinks/peaks; intensity changes as pile is disturbed; lines are triangular wedges, wider where slope changes more. Two neighbouring top corners are separated by `2·f·sin(θ/2)` for offset distance `f` and normal turn angle `θ`; the wedge area between the original vertex and the two offset corners is `½ f² sin θ`. For `f = 1.6 px`, `θ = 30°`: separation ≈ 0.83 px, wedge ≈ 0.64 px². | Do not offset each segment independently. Share one vertex offset/colour per column (vertical offset for height fields), or use averaged/miter normals with a miter limit and bevel fallback [S30][S31][S33]. Best: analytic height field (finding 1/2). |
| **Conflation** | Pixel-wide dark or background-tinted line along an *exactly shared* edge, even with watertight geometry; strongest at 45°/arbitrary slopes, absent on pixel-aligned axis edges; different on MSAA vs non-MSAA and CPU vs GPU. Background weight for two pieces is `(1−a)(1−b)`, max 0.25. | One primitive/one coverage mask (single path, single mesh or image), or pixel-align the shared edge so one side has coverage 1 and the other 0; or use a coverage-preserving compositing scheme (MSAA samples / stencil-then-cover / sparse-strip sample masks) [S1][S2][S5][S6]. Overlap only works for opaque fills. |
| **Non-shared vertices / floating-point mismatch** | Crack follows a straight shared triangle edge; appears/disappears with subpixel changes as objects move; worse at fractional scale. | Share indices and compute each vertex once; build both cells from the same bit-identical position. GPU top-left rules then guarantee no crack and no double cover [S10]. |
| **T-junction** | Crack along the long edge of a larger triangle where a neighbour has a midpoint vertex; appears when one side is subdivided more (e.g. variable-density tessellation, multi-resolution height fields). | Conforming triangulation / insert matching vertex into long edge; or overlap by a pixel ("skirt") for opaque geometry; lyon's future trapezoid tessellator flags T-junction cracks as unsolved [S12]. |
| **Sub-pixel gap with MSAA off** | Hard aliased edge; features <1 px vanish or flicker as pixel centres fall inside/outside; wedge gaps <1 px show only intermittently. | Don't rely on sub-pixel triangles for AA; add an analytic alpha ramp (fringe strip or fragment coverage) or MSAA. Top-left rule is binary coverage at sample points [S10]. |
| **Fractional scaling (1.25, 1.5)** | Seams appear only on scaled displays; logical-pixel-snapped edges land on quarter/half physical pixels; widths alternate. | Snap to **physical** pixels; express fringe/feather widths in physical pixels (`1 px / scale` logical). NanoVG, ImGui and Mapbox all divide by device pixel ratio [S30][S31][S32]. |
| **Straight-alpha interpolation** | Dark or colour-tinted fringe where colour and alpha both change; disappears if alpha is constant or RGB is constant. | Premultiply before interpolation (vertex stage or texture); error term in finding 6 [S35]. |
| **Half-float gradient stops / 8-bit output** | Visible bands in long faint ramps, not a hairline; f16 stop error is sub-LSB for normal ramps. | Dither before 8-bit quantisation (finding 5); f16 stops are adequate [S18]. |
| **Curve flattening tolerance mismatch** | Hairline only along curved edges, between separately tessellated fills with different tolerance/direction; lyon default tolerance 0.1 px [S15]. | Flatten once, reuse the same polyline for both sides; scale tolerance with DPI; one mesh/path [S13][S15]. |
| **Double-blended overlap** | Bright/tinted ridge where translucent shapes overlap; alpha `a+b−ab` instead of `max`. | Avoid overlap of translucent feathers; use shared vertices/one mesh; opaque overlap only [S1][S8]. |

### 2.2 How AA polyline/strip renderers avoid seams

**Shared miter normals and joins.** For two unit normals `n1, n2` at a joint, the miter offset achieving constant width `w` is

`m = (n1 + n2) / (1 + n1·n2) · (w/2)`, with length `(w/2) / cos(θ/2)` where `θ` is the angle between normals (`= (w/2)/sin(φ/2)` for interior angle `φ`).

The length explodes as `φ → 0`; clamp with `miter_limit` and fall back to bevel (or round). NanoVG's `nvg__calculateJoins`/`nvg__bevelJoin`/`nvg__roundJoin` and ImGui's `IM_FIXNORMAL2F` (averaged normal, inverse-length² clamped at 100, i.e. miter factor capped around 10) implement exactly this [S30][S31][S33]. Mapbox GL JS stores an extrude normal per vertex in a signed byte and caps the allowed miter limit at 2.0 [S32]. Matt DesLauriers: "when the angle connecting two segments is very sharp, the miter length grows exponentially toward infinity... limit the miter or fall back to bevel" [S33].

**NanoVG fringe geometry (zlib licence) [S30].** Every fill or stroke is expanded outward by a `fringe` width equal to one physical pixel (`ctx->fringeWidth = 1.0f / ratio`). The vertex shader passes a lateral coordinate `ftcoord.x` from 0 to 1 across the expanded strip; the fragment shader computes

`strokeMask = min(1, (1 − |2·ftcoord.x − 1|) · strokeMult) · min(1, ftcoord.y)`

with `strokeMult = (w/2 + fringe/2)/fringe`. With the strip half-extent expanded to `w/2 + fringe/2`, this equals `clamp((w/2 + fringe/2 − distance_from_centre)/fringe, 0, 1)`: a linear alpha ramp of total width `fringe` (1 physical pixel), centred on the true edge, reaching 0 exactly at the outer geometry boundary. Because alpha is 0 at the outer triangle edge, the hard rasterised boundary is invisible and internal triangle edges are watertight; no MSAA is needed. Non-convex filled paths draw their interior into the stencil first and then draw the fringe strip only where the stencil is 0, so the fringe is not double-blended with the fill of the same path (convex fills use a triangle fan followed by the fringe); separate `nvgFill` calls are still independent and can exhibit conflation. Vertex geometry for each joint is shared at the average normal; `tessTol = 0.25/ratio` [S30].

**Dear ImGui AA fill fringe (MIT) [S31].** `AddConcavePolyFilled` with `ImDrawFlags_AAFill` emits, for each boundary vertex, an inner vertex at `p − dm·AA_SIZE/2` with full colour and an outer vertex at `p + dm·AA_SIZE/2` with alpha 0, where `dm` is the averaged (<normalised>) adjacent edge normal with the miter clamp `IM_FIXNORMAL2F` (`d2 = |n0+n1|²`, `inv_len2 = min(1/d2, 100)`). The inner vertices are triangulated as the fill; a six-index strip around the boundary forms the fringe. `_FringeScale = 1/pixel_density` so the fringe stays one physical pixel at HiDPI. Modern ImGui AA lines use precomputed supersampled line textures plus an expanded fringe of the same physical width; sub-pixel-thickness lines scale alpha by `screen_thickness` rather than vanishing [S31].

**Mapbox GL JS line shader (production map renderer; ideas only, check licence) [S32].** A line segment is a quad expanded to `halfwidth + ANTIALIASING`, where `ANTIALIASING = 1/(2·devicePixelRatio)` CSS px. The vertex shader passes `v_normal = ±1` on the two sides; in the fragment shader `dist = length(v_normal) · outset` is the distance from the centreline in CSS px. With no border/blur:

`alpha = clamp((outset − dist) / blur2, 0, 1)`, `blur2 = (1/devicePixelRatio)·gamma_scale`

so the fade is `1/devicePixelRatio` CSS px = one device pixel, centred on the true half-width (`outset = halfwidth + AA`). Joins share miter vertices; round joins have extra conflict-handling geometry for overlapping border bands; `fwidth(dist)` is used for the border-edge smoothstep after `dist` is already a normalised distance [S32]. Sub-pixel-wide lines are deliberately extruded to a minimum screen width (`min_pixel = 1.05`) and their opacity diluted, so thin lines do not alias out of existence [S32].

**"Fast Prefiltered Lines" (GPU Gems 2 ch. 22, Chan & Durand) [S34].** Instead of a 1-px alpha ramp, use a precomputed 1-D intensity table indexed by normalised distance `d` from the line centre (1 at centre, 0 at `w/2 + R`). The shader evaluates four linear edge functions `E0..E3` (two sides, two ends) at the pixel and computes

`intensity = LUT(min(d0, d2)) · LUT(min(d1, d3))`

(discarding if any edge function < 0). A 32-entry LUT is plenty; use a box filter of radius `R = 1 px` for thin lines, or Gaussian `R = 2 px, σ = 1.0` for thick lines. Geometry must conservatively cover `w/2 + R`: `glLineWidth(ceil((2R + w)·√2))` and extend the endpoints. This yields arbitrary symmetric filter support at fixed runtime cost, including smooth caps. The chapter also describes Sander et al.'s discontinuity-edge overdraw for polygon silhouettes (drawing polygons first, then AA silhouette lines on top) [S34]. For a filled height field this is less attractive: the body still needs separate shading and the edge overdraw composites as another layer, risking conflation/double blending where edge lines overlap; it is best suited to opaque wire/stroke geometry, not an alpha-feathered height-field cap.

**Analytic coverage in a fragment shader.** Mapbox's `dist`-based ramp and the height-field formulas in finding 1/4 are the same idea: evaluate a signed distance (or vertical gap divided by slope magnitude) per fragment and map `[−0.5, +0.5] px` to `[0,1]`. This gives exact 1-px AA independent of triangle internal edges, needs no MSAA, and naturally supports dithering. The critical requirement is that the distance function be continuous across the whole filled surface — which the height field `g/L` is and per-quad normals are not.

**SVG/Flash.** SVG has no shared-edge topology between separate `<path>` elements, so each path is antialiased and composited independently; Ruffle's canvas/SVG backend reproduces Flash authoring seams and notes the standard workaround is overlapping paths or `shape-rendering: crispEdges` [S8][S43]. Flash itself knows all shared edges in a shape and avoids conflation; NV_path_rendering does stencil-then-cover with distinct sub-pixel samples [S1]. SVG2's `shape-rendering: crispEdges` may turn off AA and align edges to pixels [S43].

### 2.3 Height-field rendering: comparison and full recipes

Let screen `y` increase downward, surface `y = h(x)`, filled region `y ≥ h(x)`. Let `m = h′(x) = dh/dx` in px/px, `L = √(1+m²)`, vertical gap `g = y − h(x)` (positive inside), perpendicular signed distance `d = g / L`.

#### Option A — one path for the whole silhouette + one linear gradient

- **Pros:** zero internal seams/conflation; one fill per pile; on tiny-skia the silhouette gets exact analytic AA; on wgpu one lyon mesh; lowest code change.
- **Cons:** a linear gradient is a function of screen position, not of distance below the surface. A vertical gradient makes colour depend on absolute `y`, so a valley at the same screen `y` as a deep part of a peak is shaded too dark/light; the 14 px depth band is horizontal instead of parallel to the surface. It cannot put α = 0 along a varying top edge (unless the shape is a constant-height strip), so on wgpu with MSAA off the top edge is hard-aliased. Enabling MSAAx4 costs 4× triangle attachments, gives only 5 alpha levels, and iced's wgpu canvas MSAA has had bugs [S29].
- **Verdict:** good last-resort CPU/tiny-skia patch, not the final look for variable-height piles.

#### Option B — shared-vertex, multi-row strip with vertex colours (mesh)

Recipe is in finding 2. Clarifications:

- **Why row 0–2, not just a top row with alpha 0?** With only two rows (alpha 0 at `h − f·L`, alpha 1 at `h`), the edge pixel's centre at `h` would already have alpha 1, shifting the whole silhouette upward by half a pixel and making edges look hard/over-thick. Three rows put alpha = 0.5 exactly at the true surface, giving the standard 1-px centred coverage ramp.
- **Why `L` at vertices?** `y(d) = h_i + d·L_i` places the iso-depth contours parallel to the local surface. At a shared column vertex both adjacent cells use the same `y`, alpha and colour, so there is no wedge and no colour jump. Attenuating normals by the averaged slope is equivalent to the miter-normal treatment of polylines, applied to a function graph.
- **Columns can stay at 4 px.** Since no seam depends on pixel alignment in a single mesh, there is no need to snap column x positions (do not snap the sloped surface; it would jitter). Geometry in logical px is fine; define `f` and `14 px` in the units you want (physical vs logical) consistently.
- **Precision:** all coordinates `f32`; `SolidVertex2D` colours are `f32` linear RGBA, no 8-bit vertex banding.
- **Approximation error:** within a cell, alpha and colour are linearly interpolated across the triangle, while exact coverage/shading are nonlinear near kinks. With 4 px columns and snow's repose limit (`|m| ≤ 0.7`, `L ≤ 1.22`), the mismatch is sub-pixel and visually negligible; at sharp pointer-cut cliffs, clamp `L` or add duplicate-x wall vertices. If exactness at peaks matters, use Option C.

#### Option C — fragment shader sampling a 1-D height buffer (preferred on GPU)

Uniforms/inputs per pile: `x0_phys`, `dx_phys = column_spacing_logical · scale`, column count `N`, height array `H[0..N]` in physical `y` units (or logical units consistently), base `y_base_phys`, colours `top = white`, `deep = pale_blue`, shade depth `D = 14·scale` physical px (if 14 logical px is desired).

Pseudo-code (WGSL-like; `pos = @builtin(position).xy` is the physical pixel centre with origin top-left):

```wgsl
// locate cell & linear height/slope (heights H are surface y, physical px)
let u = clamp((pos.x - x0) / dx, 0.0, f32(N) - 1.0001);
let i = i32(floor(u));
let t = u - f32(i);
let h = mix(H[i], H[i+1], t);
let m = (H[i+1] - H[i]) / dx;       // dy/dx, physical px/px
let L = sqrt(1.0 + m*m);
let g = pos.y - h;                  // + inside (below surface)
let d = g / L;                      // perpendicular px
let cov = clamp(0.5 + d, 0.0, 1.0); // 1-px wide ramp
let depth = max(d, 0.0);
let c = mix(WHITE_LIN, PALE_BLUE_LIN, clamp(depth / D, 0.0, 1.0));
// optional alpha dither: cov += (tri_noise(pos) ) / 255.0; clamp
return vec4(c * cov, cov);          // premultiplied
```

Derivative-only variant (no explicit slope; use with caution at column boundaries):

```wgsl
let g = pos.y - h;
let L = max(length(vec2(dpdx(g), dpdy(g))), 1e-4); // NOT fwidth(g)
let cov = clamp(0.5 + g / L, 0.0, 1.0);
```

Implementation notes:
- **Sampling heights:** use `textureLoad` from a `texture_2d<f32>` (R32Float, N×1) or a read-only storage buffer, and interpolate manually. Hardware linear filtering of R32Float is not guaranteed; manual `mix` also gives the exact slope for free. R16Float/RG16Float would halve precision; keep f32 for heights (300 px × 1/4096 precision is plenty, but R32Float is trivial at 2 KB per pile).
- **Smooth surfaces:** linear interpolation gives a piecewise-linear silhouette with slope kinks every 4 px. If that is visible, use Catmull-Rom/monotone cubic interpolation of `H` and its analytic derivative, or raise the height sampling resolution (e.g. 2 px columns) only for rendering. The analytic formula works unchanged with any `h, m`.
- **Clipping:** restrict to the pile's band with scissor/clip bounds; for columns with `h = 0` (no pile), either output 0 alpha or clip at the pile's x-range. Pixels above the surface still run the shader (discard if `g < -L`, or rely on alpha 0); a bounding quad can start 1–2 px above the minimum height to save fill.
- **Steep slopes and cliffs:** clamp `|m|` for shading to e.g. 4–8, or detect near-vertical cells and evaluate a horizontal segment SDF / wall shading. Exact segment SDF (§1 finding 4) is the principled fix for AA; for depth on a wall, measure distance from the wall horizontally.
- **Iced wiring:** one `shader` widget covering the window or one per pile; `Primitive::prepare` uploads height/texture/instance buffers; `draw` issues one instanced quad draw in the existing render pass with premultiplied blend. Keep `antialiasing: false`. Tiny-skia fallback: Option 3 image or the snapped vector patch.

#### Exact distance vs tangent approximation

For a pixel near a kink or cliff, replace `d = g/L` in the **coverage** term with the signed Euclidean distance to the piecewise-linear boundary:

1. Inside test: `inside = (y >= h(x))` (exact for any x-monotone graph; for vertical-wall/duplicate-x representations handle per x-interval).
2. For the containing segment `[(x_i,h_i),(x_{i+1},h_{i+1})]` and its neighbours, compute `q = p − a − clamp(dot(p−a,b−a)/|b−a|², 0, 1)·(b−a)`, `dist = |q|` [S36].
3. `d = inside ? +min(dist) : −min(dist)`; `coverage = clamp(0.5 + d, 0, 1)`.
4. Depth shading away from the edge still uses `max(g,0)/L` (or the same distance to the boundary if you want shading contours that wrap around corners and walls).

For normal snow surfaces the tangent formula and segment SDF agree to <0.05 alpha except within ~1 px of kinks; the segment SDF is worth it mainly for sharp peaks and pointer-cut cliffs.

#### Cost comparison

| approach | coverage accuracy | depth shading | seams/conflation | works wgpu | works tiny-skia | rebuild cost |
|---|---|---|---|---|---|---|
| per-column gradient quads (current) | fake, along per-quad normal | discontinuous | **yes (wedge + conflation)** | yes | yes | low |
| one path + vertical gradient | renderer AA (needs MSAA on wgpu) | wrong on slopes | no | yes (aliased unless MSAA) | yes (exact AA) | low |
| shared-vertex 5-row strip | ~exact at columns; interpolated | good, parallel to surface | no | custom shader/mesh only | no (mesh ignored) | ~100 KB/pile |
| fragment-shader height field | exact per pixel | exact per pixel | no | yes via `shader` widget | no (shader unsupported) | ~2 KB heights + 1 quad |
| CPU-rasterised image + canvas Image | exact per pixel | exact per pixel | no | yes | yes | CPU loop + RGBA upload |

### 2.4 8-bit banding and dithering details

- **Why 8-bit alpha bands.** The display/compositor interprets the 8-bit channel linearly (alpha) or through sRGB (colour). Quantisation step is 1/255. A smooth ramp of length `L` with peak alpha `A` produces `255A` levels; when `L > 255A`, plateaus are multiple pixels wide and the eye sees steps [S38][S39].
- **Truncation vs rounding [S39].** Truncating `floor(signal)` biases dark by 0.5 LSB with accumulated error 0.5 LSB; round-to-nearest (`floor(x + 0.5)`) is unbiased, error ≤0.5 LSB.
- **Uniform noise `U[-0.5, 0.5)`** makes the average unbiased, but the *noise visibility* is non-uniform: almost no noise where the signal is exactly on a quantisation level, more between — "noise modulation" [S39].
- **Triangular noise** (sum of two independent `U[0,1)` minus 1, support `[-1,1)`) makes noise visibility uniform and is the empirically recommended distribution for banding-free gradients; Gaussian is worse [S38][S39].
- **Blue noise** removes the low-frequency clumps of white noise; a 64×64 tile is enough and is CC0 from Peters [S38][S40]. IGN is textureless and close to blue noise in quality; it is `fract(52.9829189 * fract(0.06711056*x + 0.00583715*y))` [S38].
- **Dither before quantisation, in the quantisation space.** Adding grain after 8-bit quantisation does not remove bands; gamma-incorrect blending exposes bands in dark areas [S38][S39]. For a linear target (including linear alpha), add noise in linear; for an sRGB-encoded RGB target, encode then dither [S39].
- **When not to bother.** The 1-px top feather of a height-field pile has only 1–2 pixels of ramp, so dithering it is pointless. Depth shading white→pale blue over 14 px is opaque and has 14 px × 4 px columns; still, if the colour difference is small (pale blue near white), its 8-bit step can be visible at dark backgrounds; dithering the RGB shading (in sRGB) costs one IGN and removes it. Long faint glows/shadows (if added later) benefit most.

---

## 3. Dead ends and myths

1. **"MSAA will fix the seams."** MSAA fixes *within-batch* correlation only when coverage remains in samples until resolve; once an AA'd primitive is resolved and blended, conflation returns [S2]. With MSAA off in this app, MSAA is not present at all. 4× MSAA gives 5 coverage levels and costs 4× attachment bandwidth; iced has had canvas+MSAA issues (#1159, #1352) [S29]. It also does nothing for per-quad shading discontinuities or for wedge gaps caused by differing normals.
2. **"Just overlap neighbouring quads by 1 px."** Standard advice for opaque SVG/Flash fills [S8], but translucent feather bands double-blend: combined alpha `a+b−ab` > `max(a,b)` (0.5 + 0.5 → 0.75), creating bright ridges along every column. It also still leaves shading discontinuities.
3. **"`fwidth(g)` gives the AA width for `g = y − h(x)`."** `fwidth` is `|dFdx| + |dFdy|`, an L1 norm; for `g` that is `|m| + 1`, up to √2 too large at 45°. It produces a thinner, noisier AA band (own test: max alpha error 0.13 vs 0.05 for a 45° line). Use `length(vec2(dFdx, dFdy))` or the analytic `√(1+m²)`.
4. **"`fwidth(dist)` on a true signed distance is exact."** It is much less wrong on a normalised distance, but `fwidth` is still an L1 norm: its value is 1 px for axis-aligned gradients and √2 px at 45°, so an "AA width of fwidth" actually varies from 1 px to 0.71 px with edge orientation. Use `length(vec2(dFdx(d), dFdy(d)))` for a rotation-invariant 1 px band. Calling `fwidth` on a raw vertical gap is the bigger error (up to 1.41× band narrowing at 45°, more on steep slopes).
5. **"One path for the silhouette plus a vertical gradient is enough."** It removes seams and conflation, but a screen-space vertical gradient shades by absolute `y`, not depth below the snow surface; valleys and ridges at the same screen height get the same colour, and the 14 px shade band is horizontal rather than parallel to the slope. On wgpu without MSAA it is also aliased.
6. **"Overdraw the top edge with a prefiltered line."** GPU Gems 2's prefiltered line can antialias an edge nicely [S34], but it is another composited primitive: on a transparent surface, overlap at line joins or against the body double-blends unless handled by stencil/union, and body shading still has to be rendered separately. Not simpler than a height-field shader/image.
7. **"Snap everything to whole pixels."** Snapping vertical column borders is good, but snapping the sloped surface to pixels would destroy AA and make the top edge stair-step and jitter as piles change by a pixel. Only snap axis-aligned boundaries; keep the surface analytic.
8. **"Half-float gradient stops cause the banding."** iced's f16 stop packing has ~1/1024 relative precision, sub-LSB for 8-bit ramps; the 8-bit framebuffer and linear interpolation dominate [S18][S38]. The f16 stops are not the seam cause either.
9. **"If the shader premultiplies afterwards, straight-alpha interpolation is fine."** No: the error term `x(1−x)(c1a2 + a1c2 − a1c1 − a2c2)` is nonzero when both colour and alpha vary [S35].
10. **"Lyon tessellation tolerance causes gaps in straight height-field quads."** Straight line segments are not flattened; tolerance only matters for curves or near-degenerate vertices [S15]. The seam bug is normal offsets/conflation, not tolerance.
11. **"Analytic AA inside each path also protects across paths."** Skia keeps coverage separate only inside one primitive; abutting primitives conflation is universal across Skia, Cairo, AGG-style scanline renderers, Qt, OpenVG and Direct2D [S1][S2][S4]. AGG makes the mechanism explicit: 8-bit `cover` is passed as a second alpha to `blend_pixel` separately from paint alpha, per polygon [S42].

---

## 4. Obscure gems

- **The Skia engineers' own 2017 thread** (skia-discuss, "Ganesh vs. Raster AA differences…"): exact explanation that coverage and alpha are separate within one primitive and conflated on write to the destination; formula `ColorFinal = Cov·Blend(Src,dst) + (1−Cov)·dst`; MSAA exception; references Porter–Duff "correlated mattes" and Ganacim et al. [S2]. This is the closest thing to official Skia documentation on conflation; Flutter #59701 points to it as the documentation to cite [S9].
- **Porter & Duff 1984's "correlated mattes"** already states the fix: when the same picture appears twice, examine all `2^n` subareas of the pixel and accumulate survivors instead of multiplying fractional coverages [S3]. That is conceptually Vello's two-colour + bitmask compositing plan 42 years later [S6].
- **AGG's `last` flag on consecutive alpha-blended line segments** (`line_to(x,y,last)`: "Flag last defines whether or not to draw the last pixel, which is important when drawing consecutive line segments with alpha-blending. There no pixels should be drawn more than once.") [S42] — a tiny API-level acknowledgement of join double-blending in a classic renderer.
- **Mapbox's sub-pixel line "dilution" trick**: if a line's projected extrusion is narrower than `min_pixel = 1.05` device-independent px, the vertex shader expands the quad to 1.05 px and scales the fragment's opacity by the ratio, so thin lines stay visible and antialias instead of aliasing out [S32]. Directly applicable to thin snow crust/edge glints <=1 px.
- **Mapbox's `insideRoundJoinConflict*` logic** in the line fragment shader exists specifically to remove a "border-background hairline" where two overlapping round-join pieces disagree about coverage/colour [S32] — a real-world example of how hard overlapping AA geometry gets.
- **Iced's built-in gradient noise and smoothstep**: `smoothstep` between stops (zero slope at every stop) and a `sin`-hash dither of ±0.3 LSB in linear premultiplied space [S16]. Worth knowing before tuning any iced gradient; it may explain why gradients look flatter/softer than expected and why the CPU backend (linear, no dither) looks different.
- **Tiny-skia CPU colour order quirk**: `(b,g,r,a)` passed to a `(r,g,b,a)` constructor in `iced_tiny_skia::geometry::into_paint` [S22]. If CPU snow shading looks pinkish instead of pale blue, this is a likely cause; verify.
- **Ganacim et al.'s gamma-space AA note**: evaluating AA coverage in gamma space makes dark shapes look wider than intended; linear-light coverage is physically correct, sRGB-space coverage matches user expectations. Their renderer supports both [S4][S2].
- **Exact height-field AA via local segment SDF** (own synthesis of IQ's `sdgSegment` [S36] with the height graph): checking the containing segment and its neighbours gives true Euclidean distance at peaks and cliffs for a few extra ALU ops in the 1-px edge band; most implementations never bother and either round peaks wrongly or require supersampling.

---

## 5. Sources

- **[S1]** Kilgard & Bolz, *GPU-accelerated Path Rendering* (SIGGRAPH Asia 2012, ACM TOG), NVIDIA preprint PDF — [read] — §4.1.2 "Conflation Avoidance": coverage vs opacity, 40/60 shared-edge example, Cairo/Skia/Qt/OpenVG/Direct2D conflation, Flash shared-edge avoidance, stencil-then-cover. http://developer.download.nvidia.com/devzone/devcenter/gamegraphics/files/opengl/gpupathrender.pdf (landing page: https://developer.nvidia.com/gpu-accelerated-path-rendering)
- **[S2]** skia-discuss thread, "Ganesh vs. Raster AA differences with off-pixel rendering" (Aug 2017) — [read] — Skia engineers: coverage and alpha kept separate within one primitive, conflated when written to destination; "overlapping or abutting primitives exhibit conflation"; formula; MSAA exception; MSAA resolves conflate again. https://groups.google.com/g/skia-discuss/c/2ULlxsL8Aek/m/phyycURxAAAJ
- **[S3]** Porter & Duff, *Compositing Digital Images* (SIGGRAPH 1984) — [read] — "correlated mattes": fractional-coverage multiplication breaks; must examine all 2^n subareas. https://keithp.com/~keithp/porterduff/p253-porter.pdf
- **[S4]** Ganacim, Lima, de Figueiredo, Nehab, *Massively-Parallel Vector Graphics* (2014) — [read] — independent blending of abutting triangles conflates coverage into alpha; Cairo/Adobe Reader/Quartz show the underlying mesh; gamma-space AA widens dark shapes. http://w3.impa.br/~diego/publications/GanEtAl14.pdf
- **[S5]** Vello issue #49, "Conflation artifacts" (2020) — [read] — exact-area AA + Porter-Duff conflation; Flash; SVG path with opposite winding signs producing a diagonal gap inside a shape; multi-sample proposal. https://github.com/linebender/vello/issues/49
- **[S6]** Vello issue #1953, "Plan for conflation artifact free compositing" (2026) — [read] — sparse strips with subpixel sample masks, two-colour + bitmask pixel state, state-machine compositing. https://github.com/linebender/vello/issues/1953
- **[S7]** Vello issue #417, "Display problem when two rectangles are close to each other" — [read] — adjacent rectangles show gap; MSAA fixes within-path but not cross-path compositing conflation (Raph Levien comment). https://github.com/linebender/vello/issues/417
- **[S8]** Ruffle issue #26, "Seams between fills in canvas renderer" — [read] — shared-edge seams in SVG/canvas AA; standard advice overlap paths or `shape-rendering: crispEdges`; Flash generates non-overlapping shared paths. https://github.com/ruffle-rs/ruffle/issues/26
- **[S9]** Flutter issue #59701, "Document how AA works … and what conflation artifacts are expected" — [read] — Flutter/Skia AA limitation, points to skia-discuss thread [S2] and #58547. https://github.com/flutter/flutter/issues/59701
- **[S10]** Fabian Giesen, "The barycentric conspiracy" (2013) and "Triangle rasterization in practice" (2013) — [read] — top-left fill rule, D3D10 8-bit subpixel snapping, all triangles must share the sampling grid to avoid gaps/double hits. https://fgiesen.wordpress.com/2013/02/06/the-barycentric-conspirac/ and https://fgiesen.wordpress.com/2013/02/08/triangle-rasterization-in-practice/
- **[S11]** lyon issue #185, "Anti-aliasing" — [read] — lyon doesn't implement AA; needs contour strips/normals from tessellators. https://github.com/nical/lyon/issues/185
- **[S12]** lyon issue #271, "New tessellator" — [read] — trapezoidal decomposition must avoid cracks at T-junctions between trapezoids; Pathfinder doesn't handle it yet. https://github.com/nical/lyon/issues/271
- **[S13]** lyon issue #537, "Incorrect path tesselation" — [read] — missing triangle at curve-to-line join depending on tolerance. https://github.com/nical/lyon/issues/537
- **[S14]** lyon issue #847, "Miter limit inconsistent with other SVG renderers" — [read] — miter limit behaviour differs from Inkscape/Chromium/Firefox. https://github.com/nical/lyon/issues/847
- **[S15]** lyon_tessellation docs, `FillOptions` / `StrokeOptions`; lyon source `crates/tessellation/src/fill.rs` — [read] — `DEFAULT_TOLERANCE = 0.1` logical px maximum curve-to-chord distance; `FillTessellator` uses `options.tolerance * 0.5` internally for vertex collapsing. https://docs.rs/lyon_tessellation/1.0.23/lyon_tessellation/struct.FillOptions.html ; https://docs.rs/lyon_tessellation/1.0.23/lyon_tessellation/struct.StrokeOptions.html ; https://github.com/nical/lyon/blob/main/crates/tessellation/src/fill.rs
- **[S16]** iced 0.14.0 source, `wgpu/src/shader/triangle/gradient.wgsl`, `wgpu/src/shader/color.wgsl` — [read] — premultiplied stops, `smoothstep` between stops, ±0.3/255 sin-hash dither, max 8 stops, flat gradient per vertex. https://github.com/iced-rs/iced/blob/0.14.0/wgpu/src/shader/triangle/gradient.wgsl and https://github.com/iced-rs/iced/blob/0.14.0/wgpu/src/shader/color.wgsl
- **[S17]** iced 0.14.0 source, `wgpu/src/shader/triangle/solid.wgsl` — [read] — premultiplies vertex colour in vertex shader before interpolation. https://github.com/iced-rs/iced/blob/0.14.0/wgpu/src/shader/triangle/solid.wgsl
- **[S18]** iced 0.14.0 source, `graphics/src/gradient.rs` — [read] — `stops: [Option<ColorStop>; 8]`, f16 packing of colours and offsets, linear colour packing. https://github.com/iced-rs/iced/blob/0.14.0/graphics/src/gradient.rs
- **[S19]** iced 0.14.0 source, `graphics/src/geometry/frame.rs` — [read] — canvas `Frame` methods: fill, fill_rectangle, stroke, fill_text, draw_image, draw_svg, transforms/clips; no mesh submission. https://github.com/iced-rs/iced/blob/0.14.0/graphics/src/geometry/frame.rs
- **[S20]** iced 0.14.0 source, `graphics/src/mesh.rs` — [read] — `Mesh::Solid`/`Mesh::Gradient`, `SolidVertex2D { position, color }` (linear RGBA), `GradientVertex2D`. https://github.com/iced-rs/iced/blob/0.14.0/graphics/src/mesh.rs
- **[S21]** iced 0.14.0 source, `tiny_skia/src/lib.rs` — [read] — `draw_mesh` logs "iced_tiny_skia does not support drawing meshes" (both variants). https://github.com/iced-rs/iced/blob/0.14.0/tiny_skia/src/lib.rs
- **[S22]** iced 0.14.0 source, `tiny_skia/src/geometry.rs` — [read] — each fill is a separate primitive with `anti_alias: true`; solid and gradient colours passed as `(b,g,r,a)` to `tiny_skia::Color::from_rgba(r,g,b,a)`. https://github.com/iced-rs/iced/blob/0.14.0/tiny_skia/src/geometry.rs
- **[S22a]** tiny-skia 0.11.4 source, `src/pipeline/blitter.rs` — [read] — `// TODO: ignore when dither_rate is non-zero` (no gradient dithering). https://github.com/linebender/tiny-skia/blob/master/src/pipeline/blitter.rs
- **[S23]** iced 0.14.0 source, `renderer/src/fallback.rs`, `wgpu/src/window/compositor.rs`, `wgpu/src/triangle.rs`, `wgpu/src/geometry.rs` — [read] — backend selection (`ICED_BACKEND`, wgpu then tiny-skia), custom primitives unsupported on secondary, sRGB surface selection, `PREMULTIPLIED_ALPHA_BLENDING`, canvas fills tessellated with `FillOptions::default()` and emitted as `Mesh::Solid`/`Gradient`. https://github.com/iced-rs/iced/blob/0.14.0/renderer/src/fallback.rs ; https://github.com/iced-rs/iced/blob/0.14.0/wgpu/src/window/compositor.rs ; https://github.com/iced-rs/iced/blob/0.14.0/wgpu/src/triangle.rs ; https://github.com/iced-rs/iced/blob/0.14.0/wgpu/src/geometry.rs
- **[S24]** iced 0.14.0 source, `widget/src/shader.rs`, `widget/src/shader/program.rs`, `wgpu/src/primitive.rs` — [read] — custom wgpu primitive API (`Pipeline::new(device,queue,format)`, `prepare`, `draw(render_pass)`); shader widget is wgpu-specific. https://github.com/iced-rs/iced/blob/0.14.0/widget/src/shader.rs ; https://github.com/iced-rs/iced/blob/0.14.0/widget/src/shader/program.rs ; https://github.com/iced-rs/iced/blob/0.14.0/wgpu/src/primitive.rs
- **[S25]** iced 0.14.0 source, `wgpu/src/layer.rs`, `tiny_skia/src/layer.rs` — [read] — draw category order: quads, triangles, primitives, images, text (wgpu); quads, primitives, images, text (tiny-skia); images keep order. https://github.com/iced-rs/iced/blob/0.14.0/wgpu/src/layer.rs and https://github.com/iced-rs/iced/blob/0.14.0/tiny_skia/src/layer.rs
- **[S26]** iced 0.14.0 source, `wgpu/src/geometry.rs` — [read] — canvas `fill` uses `FillOptions::default()`, transforms path, produces `Mesh`; stroke likewise. https://github.com/iced-rs/iced/blob/0.14.0/wgpu/src/geometry.rs
- **[S27]** iced 0.14.0 source, `wgpu/src/image/atlas.rs`, `wgpu/src/image/mod.rs` — [read] — `MAX_SIZE = 2048`, fragmented image entries split into tile instances across atlas layers; straight-alpha sRGB atlas textures. https://github.com/iced-rs/iced/blob/0.14.0/wgpu/src/image/atlas.rs and https://github.com/iced-rs/iced/blob/0.14.0/wgpu/src/image/mod.rs
- **[S28]** iced 0.14.0 source, `wgpu/src/shader/image.wgsl`, `wgpu/src/image/mod.rs` — [read] — image texture sampled as sRGB, alpha multiplied through `SrcAlpha` blend; image edges get a rounded-box SDF AA ramp. https://github.com/iced-rs/iced/blob/0.14.0/wgpu/src/shader/image.wgsl ; https://github.com/iced-rs/iced/blob/0.14.0/wgpu/src/image/mod.rs
- **[S29]** iced issue tracker — [read] — #3554 "vello_cpu: 14 bugs, parity and performance issues…" (tiny-skia meshes not drawn, snap/fractional-pixel image issues etc.): https://github.com/iced-rs/iced/issues/3554 ; #1159 "canvas will not work correct with wgpu enabled antialiasing": https://github.com/iced-rs/iced/issues/1159 ; #834 "Canvas arcs antialiasing worse than glow": https://github.com/iced-rs/iced/issues/834 ; #1352 "Canvas panics when MSAA is enabled and a dimension is greater than 2048": https://github.com/iced-rs/iced/issues/1352 ; #1946 "Stroke paths are offset by 0.5px": https://github.com/iced-rs/iced/issues/1946 ; #2976 "Arc/Circle Stroke has break in path on wgpu backend": https://github.com/iced-rs/iced/issues/2976 ; #3017 "Images always drawing on top of shapes in canvas": https://github.com/iced-rs/iced/issues/3017
- **[S30]** NanoVG source (zlib licence), `src/nanovg.c`, `src/nanovg_gl.h` — [read] — `fringeWidth = 1/ratio`, `tessTol = 0.25/ratio`, `strokeMult`, `strokeMask` 1-px ramp, bevel/round join geometry, stencil fill then fringe strip. https://github.com/memononen/nanovg/blob/master/src/nanovg.c and https://github.com/memononen/nanovg/blob/master/src/nanovg_gl.h
- **[S31]** Dear ImGui source (MIT), `imgui_draw.cpp`, `imgui_internal.h` — [read] — AA fill fringe with averaged normals and `IM_FIXNORMAL2F` clamp (100), inner opaque/outer transparent vertices offset by `AA_SIZE/2`, `_FringeScale = 1/pixel_density`, supersampled AA line textures + fringe. https://github.com/ocornut/imgui/blob/master/imgui_draw.cpp and https://github.com/ocornut/imgui/blob/master/imgui_internal.h
- **[S32]** Mapbox GL JS, `src/shaders/line.vertex.glsl`, `src/shaders/line.fragment.glsl` — [read] — miter extrude normals (byte-encoded, miter limit 2.0), `ANTIALIASING = 1/dpr/2`, `dist = length(v_normal)·outset`, 1-device-pixel alpha ramp, `fwidth` border AA, round-join conflict geometry, sub-pixel dilution min 1.05 px. https://github.com/mapbox/mapbox-gl-js/blob/main/src/shaders/line.vertex.glsl and https://github.com/mapbox/mapbox-gl-js/blob/main/src/shaders/line.fragment.glsl (Mapbox GL JS v2 licence is not MIT; ideas only.)
- **[S33]** Matt DesLauriers, "Drawing Lines is Hard" (2015) — [read] — triangulated lines, normals/miter expansion, feathered edge triangles, fragment-shader projection AA, miter blow-up and miter limit/bevel fallback. https://mattdesl.svbtle.com/drawing-lines-is-hard
- **[S34]** Eric Chan & Frédo Durand, GPU Gems 2 ch. 22, "Fast Prefiltered Lines" — [read] — prefiltered 32-entry LUT indexed by normalised distance, `intensity = lookup(min(d0,d2))·lookup(min(d1,d3))`, box R=1 / Gaussian R=2 σ=1, conservative width `ceil((2R+w)√2)`, silhouette overdraw. https://developer.nvidia.com/gpugems/gpugems2/part-iii-high-quality-rendering/chapter-22-fast-prefiltered-lines
- **[S35]** Inigo Quilez, "The Math of Premultiplied Alpha" — [read] — straight-alpha interpolation error term `x(1−x)(c1a2 + a1c2 − a1c1 − a2c2)`; premultiplied interpolation identity; black edges. https://iquilezles.org/articles/premultipliedalpha/
- **[S36]** Inigo Quilez, "2D SDFs and gradients" — [read] — SDF gradients with |∇f|=1; `sdgSegment` point-to-segment distance/gradient code. https://iquilezles.org/articles/distgradfunctions2d/
- **[S37]** Inigo Quilez, "Directional derivative" — [read] — directional derivative equals gradient dot direction; useful background for derivative-based shading. https://iquilezles.org/articles/derivative/
- **[S38]** Bart Wronski, "Dithering part three – real world 2D quantization dithering" (2016) — [read] — 8-bit banding, Bayer, Interleaved Gradient Noise formula, blue noise, triangular noise, 64×64 tileable pattern. https://bartwronski.com/2016/10/30/dithering-part-three-real-world-2d-quantization-dithering/
- **[S39]** Mikkel Gjøl, *Banding in Games: A Noisy Rant* (Playdead, rev. 5) — [read] — truncation bias, uniform/triangular noise intervals, noise modulation, GPU rounding dither range `[-1,1]`, dither before quantisation and in the target colour space, gamma-incorrect banding. http://loopit.dk/banding_in_games.pdf
- **[S40]** Christoph Peters, "Free blue noise textures" (2016) — [read] — CC0, tileable 16²–1024² blue-noise textures, 8/16-bit PNG. https://momentsingraphics.de/BlueNoise.html
- **[S41]** Jorge Jimenez, "Next Generation Post Processing in Call of Duty: Advanced Warfare" (SIGGRAPH 2014) — [read] — original Interleaved Gradient Noise presentation (slides linked; formula quoted in [S38]). http://www.iryoku.com/next-generation-post-processing-in-call-of-duty-advanced-warfare
- **[S42]** AGG 2.6 documentation mirror (BSD/AGG-PL dual licence), `agg-doc/basic_renderers/basic_renderers.agdoc.html`, `agg-doc/scanlines/scanlines.agdoc.html`, `agg-doc/introduction/introduction.agdoc.html` — [read] — coverage ("cover") as a second alpha passed to `blend_pixel(x,y,c,cover)` alongside colour alpha; 8-bit cover; 24.8 subpixel primitives; consecutive line `last` flag to avoid drawing pixels more than once under alpha blending. https://github.com/ghaerr/agg-2.6/blob/master/agg-doc/basic_renderers/basic_renderers.agdoc.html and https://github.com/ghaerr/agg-2.6/blob/master/agg-doc/scanlines/scanlines.agdoc.html
- **[S43]** MDN, `shape-rendering` (SVG) — [read] — `crispEdges` may turn off antialiasing and align edges to device pixels; used by Ruffle as workaround [S8]. https://developer.mozilla.org/en-US/docs/Web/SVG/Attribute/shape-rendering
