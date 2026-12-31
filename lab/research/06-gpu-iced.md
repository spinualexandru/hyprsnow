# GPU particle rendering with wgpu, inside iced

Scope: `iced` 0.14.0 (default features incl. `wgpu`, `tiny-skia`, `web-colors`, `canvas`, `image`), `iced_layershell` 0.19.1, `layershellev` 0.19.1, `iced_wgpu` 0.14.0, `iced_graphics` 0.14.0, `iced_widget` 0.14.2, `iced_renderer` 0.14.0, `wgpu` 27.0.1, `wgpu-types` 27.0.1, `wgpu-core` 27.0.3, `wgpu-hal` 27.0.4.

Local crate sources were read directly; line numbers below refer to the exact versions in the cargo registry (same code as the matching docs.rs / GitHub tag). Web sources were opened and read unless labelled otherwise. Anything marked **own calculation** is arithmetic, not a measurement.

---

## 1. Top findings (ranked)

### 1. iced 0.14 asks wgpu for `HighPerformance` unless `WGPU_POWER_PREF` is set — override it from code, and call `disable_clipboard()`

**What.** `iced_wgpu-0.14.0/src/window/compositor.rs:84-89`:

```rust
power_preference: wgpu::PowerPreference::from_env()
    .unwrap_or(wgpu::PowerPreference::HighPerformance),
```

`wgpu::PowerPreference::from_env()` reads `WGPU_POWER_PREF` (`low` / `high` / `none`, case-insensitive) at call time (`wgpu-types-27.0.1/src/lib.rs:220-230`, `env.rs` uses `std::env::var`). `wgpu-core-27.0.3/src/instance.rs:498-534` sorts adapters: `LowPower` puts `IntegratedGpu` before `DiscreteGpu`; `HighPerformance` puts `DiscreteGpu` first. iced 0.14 changed the default from "LowPower if AA off" to `HighPerformance` (changelog entry for PR #2813). A real iced 0.14.0 user on a hybrid laptop (AMD iGPU + NVIDIA dGPU) filed #3143 showing iced 0.13.1 selected the iGPU and 0.14.0 selected the dGPU; the workaround in the thread is exactly `unsafe { std::env::set_var("WGPU_POWER_PREF", "low") };` before starting iced. wgpu #9912 has an iced-on-Wayland log where `HighPerformance` selects an RTX 5070 while an AMD iGPU is present, and reports ~1.5 s startup versus instant with tiny-skia. A comment in #2810 reports an idle dGPU costs ~7 W and roughly halves laptop battery life.

**Why it matters here.** This is a full-screen decoration that runs all day. Rendering it on the dGPU keeps the dGPU powered and forces a cross-GPU handoff to a compositor running on the iGPU. iced_layershell exposes no settings field for this: `iced_layershell/src/build_pattern/application.rs:604-613` builds `iced_graphics::Settings` with only font/size/AA/`..Default::default()`; `iced_wgpu::Settings` has no power-preference field (`iced_wgpu-0.14.0/src/settings.rs:8-28`). All the wgpu knobs in iced are environment variables read inside `iced_wgpu`/`iced_renderer`.

**Recipe (works without asking the user).** Put this at the very top of `main()`, before `iced_layershell::daemon(...).run()` (and before any thread is spawned):

```rust
fn main() -> Result<(), iced_layershell::Error> {
    // iced_wgpu reads WGPU_POWER_PREF lazily when the compositor is created,
    // which iced_layershell does on the first surface refresh, after run() starts.
    if std::env::var_os("WGPU_POWER_PREF").is_none() {
        // SAFETY: called first thing in main, before any thread is spawned.
        unsafe { std::env::set_var("WGPU_POWER_PREF", "low") };
    }
    iced_layershell::disable_clipboard(); // no text input in a snow overlay
    // ... existing daemon(...).style(...).settings(...).run()
}
```

Why this works:
- `iced_layershell` creates the compositor lazily: `create_compositor()` is called on the first `LayerShellEvent::Window(Refresh)` (`iced_layershell-0.19.1/src/multi_window.rs:326-348` and `:360-385`), i.e. after `.run()` has entered the event loop. `Compositor::request()` then calls `PowerPreference::from_env()`.
- `disable_clipboard()` sets a flag so `create_compositor()` skips `smithay_clipboard::Clipboard::connect()`, which otherwise spawns an always-on Wayland worker thread. The source comment estimates that thread at **~0.4 % CPU** (`multi_window.rs:337-346`, `lib.rs:43-46`). The project has no text input, so this is free.
- Rust 2024 makes `set_var` unsafe; the only real hazard is another thread reading the environment concurrently. iced_layershell spawns no threads until the runtime/clipboard starts inside `run()`. If the app spawns its own threads in `main`, set the variable before doing so.
- Preserve user overrides by checking `var_os(...).is_none()`.

**Alternative overrides if env vars are unacceptable:**
1. Fork/patch `iced_wgpu` (one line: replace `.unwrap_or(HighPerformance)` with `.unwrap_or(LowPower)`) via `[patch.crates-io]`. This is the only way to change `desired_maximum_frame_latency`, `max_bind_groups`, or `MemoryHints` too.
2. Bypass iced_layershell and write the Wayland loop yourself (sctk + wgpu); then `RequestAdapterOptions { power_preference: LowPower, .. }` is yours. See §2.8.
3. `WGPU_ADAPTER_NAME` is only honored by `wgpu::util::init` (`wgpu-27.0.1/src/util/init.rs:6-44`); iced calls `Instance::request_adapter` directly, so that variable does nothing here.

**Expected effect.** iGPU/compositor-local rendering, dGPU can power down; no visual change. **Effort:** 5 minutes. **Risks:** (a) `set_var` before threads only; (b) if the iGPU is not a compatible surface adapter (some broken drivers, see #2810 comments), LowPower still picks the dGPU or fails — the user can set `WGPU_POWER_PREF=high`; (c) wgpu still enumerates all adapters at startup, which on some NVIDIA+Wayland setups wakes the dGPU and costs ~1.5 s even when LowPower wins (#9912 comment); (d) iced's `enumerate_adapters` logging in `compositor.rs:70-78` runs only when log level ≥ Info, but `request_adapter` itself enumerates.

**Sources:** iced #3143 [read], iced #2810 [read], wgpu #9912 [read], `iced_wgpu/src/window/compositor.rs:84-89` [read], `wgpu-types/src/lib.rs:220-230` [read], `wgpu-core/src/instance.rs:498-534` [read], `iced_layershell/src/multi_window.rs:326-348, 360-385` [read], `iced_layershell/src/lib.rs:43-46` [read].

---

### 2. Replace the per-frame canvas/image path with one `shader` widget primitive: one pipeline, one bind group, one instanced draw call, one render pass

**What today's code does per frame** (details in §2.1):
- Every flake/sparkle is an iced `canvas::Image`; `iced_wgpu` builds an **88-byte `Instance`** per image (`iced_wgpu/src/image/mod.rs:620-633`), writes all of them through a staging belt each frame (200 × 88 = **17.6 KB**), and draws them as **6-vertex quads covering the rotated axis-aligned bounding box** (up to 2× wasted area at 45°), sampling a 2048² atlas with **no mipmaps** (`atlas.rs:13-14, 66`).
- The live canvas `Frame` always pushes an **empty mesh group** and **empty text group** (`iced_wgpu/src/lib.rs:875-882`, `layer.rs:219-230, 245-256`). Those non-empty vectors force `triangle::render()` to open a **separate render pass with `LoadOp::Load`/`StoreOp::Store`** and split the main pass in two (`iced_wgpu/src/lib.rs:497-531, 605-624`; `triangle.rs:289-335`). With a cached pile present, that triangle pass is needed for the pile; with `piles: None` it is an empty pass. The empty text group also creates a cryoglyph text renderer on first use and calls text prepare/render every frame.
- The cached pile is **not one draw call**: `draw_pile` calls `frame.fill(...)` once per 8 px segment (`src/render.rs:80-120`), and `iced_wgpu` emits **one `draw_indexed` + one scissor + one 256-byte dynamic uniform offset per mesh** (`triangle.rs:475-600`). A 1920 px ground row is ~240 meshes/draw calls per frame (480 at 4K); the cache only avoids re-tessellation/upload, not the draw calls.

**Recipe.**
1. Keep the existing `canvas` renderer as the tiny-skia fallback; add a `Shader` widget (full-window `width(Fill).height(Fill)`) when wgpu is active.
2. One `Primitive` type and one `Pipeline`:
   - vertex buffer: one static quad (or `vertex_index` 0..6) + one **32-byte instance buffer** (`pos: vec2<f32>`, `rot: vec2<f32>` = cos/sin, `size: f32`, `kind: u32`, `opacity: f32`, `seed: u32`); or 16 bytes packed if you want (rotation 16-bit, size 16-bit, kind/opacity bytes) — 32 B is only 4.8 KB/frame at 150 flakes, 192 KB at 6000.
   - sort instances **far to near on the CPU** (counting sort into depth buckets) and upload in that order; alpha "over" blending is order-dependent. For tiny sparse dots an unsorted single draw is usually indistinguishable; for overlapping bokeh/sparkles sort.
   - fragment shader: procedural SDF shapes for built-in sprites (dot/soft dot/bokeh/6-arm crystal) and/or a **2D array texture with mipmaps** for user-supplied petal/leaf images. Output **premultiplied** colour (`vec4(rgb * a, a)`) and use `BlendState::PREMULTIPLIED_ALPHA_BLENDING` (One / OneMinusSrcAlpha for both colour and alpha). This matches what a Wayland compositor expects and avoids dark fringes from straight-alpha filtering.
   - draw the pile in the same pipeline as one (or a few) big quads sampling a height buffer (finding 3), so the whole overlay is **1 draw call** (flakes + sparkles + pile) and **1 render pass** (iced's initial `LoadOp::Clear` pass).
3. `Primitive::draw()` returning `true` shares iced's existing render pass; only return `false` (and implement `render()`) if you need a depth attachment or a compute dispatch (see §2.2).
4. Buffer update: `queue.write_buffer(&instances, 0, bytemuck::cast_slice(&instances_vec))` in `prepare` (buffer usage `VERTEX | COPY_DST`). For one buffer of ≤192 KB/frame this is simpler than a staging belt and safe with iced's queue ordering. See §2.3 for why a persistently mapped vertex buffer is not available under iced.

**Why it matters.** Draw calls drop from ~240+ to 1–2, render passes from 3 to 1, per-frame image instance staging from 17.6 KB (at 150 flakes) to 4.8 KB, and there is no per-image atlas lookup/HashMap walk or staging belt round trip. Tight rotated quads eliminate the 2× bounding-box overdraw of rotated sprites. The pile heightfield shader removes the seam bug (see finding 3).

**Effort:** medium–high (WGSL + Rust pipeline + custom image upload/mipmaps + fallback selection). **Risks / constraints:**
- iced's device has **`max_bind_groups = 2`** and **`Features::empty()`** (no push constants, no `f16`, no `FLOAT32_FILTERABLE`, no `MAPPABLE_PRIMARY_BUFFERS`). Put uniforms + height buffer + texture + sampler in one bind group (group 0) and keep ≤2 groups. (`iced_wgpu/src/window/compositor.rs:155-171`; `wgpu-core/src/device/resource.rs:471`.)
- iced's `primitive::Storage` is shared across all windows via `Arc<RwLock<Storage>>` in `Engine` (`engine.rs:18, 46`), so a `Pipeline` is one-per-process, not per-surface. iced_layershell presents surfaces sequentially (`multi_window.rs:580`), so one shared buffer is safe with one shader widget per surface; two primitives of the same type prepared before either renders in one surface would overwrite each other's buffer (iced prepares all primitives before rendering any; `lib.rs:357-378` then `:533-575`). Key per-surface resources by viewport size if needed.
- Under the tiny-skia fallback the shader primitive is silently dropped with a warning (`iced_renderer-0.14.0/src/fallback.rs:437-456`); keep the canvas path.
- With default `iced` features (`web-colors` on), `GAMMA_CORRECTION=false`: the surface is a non-sRGB format (real log: `Rgba8Unorm`), and blending happens in sRGB-encoded space. Match the existing look by writing sRGB-space colours (no linear conversion) and premultiplying there. If you disable default features to turn `web-colors` off, the target becomes sRGB and colours must be linear (iced's `color::pack` does `into_linear()`); alpha fades are then blended in linear light (better, but slightly different from the canvas look).
- `Primitive` must be `Debug + MaybeSend + MaybeSync + 'static` (`iced_wgpu/src/primitive.rs:14`); `Cell` fields are not `Sync` — use atomics or look up by bounds.

**Sources:** `iced_wgpu/src/primitive.rs`, `image/mod.rs`, `image/atlas.rs`, `triangle.rs`, `lib.rs` [read]; iced `examples/custom_shader` at tag 0.14.0 [read]; §2.2–2.3.

---

### 3. Draw the pile analytically from a 1D height buffer: one quad, Catmull-Rom sampling, analytic AA — fixes the black-line seam bug and removes ~240 draw calls

**What.** Today each 8 px pile segment is a separate gradient-filled quad, and each quad's top vertices are offset along its own normal; adjacent quads do not share top vertices, so convex kinks open wedges that show the desktop, and shading is discontinuous because depth is measured along each segment's normal. A single fragment-shaded quad over the pile's bounding box has none of these problems: the surface is one continuous function `y = base - h(x)`.

**Recipe.**
- Keep the existing 1D column-height array (4 px bins) on the CPU. Upload it to the GPU only when the pile changes (currently ≤4×/s, or every frame while disturbed): `queue.write_buffer` of `N × f32` (480 columns at 1080p/4 px = 1.9 KB; 960 at 4K = 3.8 KB).
- GPU representation:
  - **Storage buffer** `var<storage, read> heights: array<f32>` — fastest and simplest on Vulkan; `max_storage_buffers_per_shader_stage` is 8 (default limits) or 4 (downlevel limits), and iced's device allows it on desktop. Not available on GLES 3.0/WebGL2.
  - **Texture fallback**: `R32Float` (or `R16Float`) 2D texture of size `(N, 1)`; sample with `textureLoad(t, vec2<i32>(i, 0), 0)` (no sampler, no filterability requirement). `R32Float` is **not filterable** unless `Features::FLOAT32_FILTERABLE` is enabled, and iced requests `Features::empty()`, so do **not** bind a linear sampler to it. `R16Float` is filterable by default in wgpu 27 (`wgpu-types-27.0.1/src/lib.rs:3263-3295`), but we want manual cubic anyway. For a 1D field, `R32Float` + `textureLoad` is the portable choice; `R16Float` halves memory but has a 0.25 px step at 300 px height (10-bit mantissa; **own calculation**), which is borderline for a 1 px AA edge, so `R32Float` removes all quantisation concerns for 2–4 KB.
  - Multiple piles: put all rows in one buffer/texture and pass `base_index` per pile in the quad's instance/uniform; no dynamic uniform offsets needed. If you do use dynamic uniform offsets, alignment is 256 B (`Limits::defaults().min_uniform_buffer_offset_alignment = 256`, `wgpu-types/src/lib.rs:805`).
- Catmull-Rom 1D interpolation in the fragment shader (4 texel fetches, `C1` continuous):

```wgsl
fn catmull_rom(h0: f32, h1: f32, h2: f32, h3: f32, t: f32) -> f32 {
    // h0 = H[i-1], h1 = H[i], h2 = H[i+1], h3 = H[i+2]
    let a = -0.5 * h0 + 1.5 * h1 - 1.5 * h2 + 0.5 * h3;
    let b = h0 - 2.5 * h1 + 2.0 * h2 - 0.5 * h3;
    let c = -0.5 * h0 + 0.5 * h2;
    return ((a * t + b) * t + c) * t + h1;
}
```

  Clamp indices to `[0, N-1]` (or pad the uploaded row with 2 clamped texels on each side to avoid edge flattening). The slope `dh/dx` can be obtained analytically from the same cubic's derivative for continuous normal shading.
- Fragment shading: let `surface_y = base_y - h`. For a pixel at `p.y`:
  - coverage `cov = clamp(surface_y - p.y + 0.5, 0.0, 1.0)` gives a 1 px analytic AA edge (or use `smoothstep(-0.5, 0.5, d)`); no MSAA needed.
  - depth below surface `d = p.y - surface_y`; shade `mix(white, pale_blue, smoothstep(0.0, 14.0, d))` reproduces the 14 px depth gradient continuously.
  - output `vec4(col * cov, cov)` premultiplied.
- Geometry: one quad from `pile.x` to `pile.x + width`, from `base_y - max_height` to `base_y`; scissor to that rectangle. Skip the quad if max height is ~0. If a pile has holes/walls (`!open`), either keep them as zero height (they are trenches) or split into a few runs.

**Expected effect.** Removes the wedge gaps and shading discontinuities (the reported black lines), replaces ~240 gradient meshes/draw calls (and 240 scissor/uniform-offset state changes) per 1920 px row with 1 draw call, and needs no lyon tessellation. **Effort:** medium. **Risks:** (a) vertical cliffs (pointer trenches) become a steep ramp over one 4 px bin instead of a vertical wall; if that matters, add a column-wise coverage test or supersample only near steep slopes; (b) heightfield is single-valued in x, which matches the existing pile model; (c) GLES 3.0 has no SSBO → use the `R32Float` textureLoad path; (d) `R32Float` must be bound as `TextureSampleType::Float { filterable: false }`.

**Sources:** `wgpu-types-27.0.1/src/lib.rs:3263-3295, 1450-1459, 782-819` [read]; project `src/render.rs:50-125` [read]; §2.5.

---

### 4. Make the bulk of the flakes stateless in the vertex shader; use hybrid "launch records" only where collisions/pointer/wind need CPU state

**What.** A stateless particle's position is a pure closed-form function of its birth data and the current time, evaluated in the vertex shader; the CPU uploads only a small globals uniform per frame (time, resolution, scale, wind), not per-particle data. The brief's "CPU uploads 16 bytes per frame" is this: a 16-byte `vec4(time, wind_x, wind_y, scale)` or a 32-byte globals block. Per-flake static data (seed, spawn time, origin, terminal velocity, flutter phases, kind, size) is uploaded once when the flake is born or relaunched.

**Why it fits / where it does not.** Latta (2004) introduced the stateless/state-preserving split and is explicit: stateless systems are ideal for "small and simple effects without influence from the local environment"; "larger effects that require interaction with the environment are less suitable" because a closed form "can hardly react to a dynamic environment" [read]. Our interactive flakes collide with window ledges, piles, the pointer and spatially varying turbulence, so the foreground layer cannot be purely stateless. But:
- The existing sim already splits flakes into **distant** and **nearby** (`scene.flakes.split_at(scene.distant_count)`); the distant parallax layer could be pure GPU-stateless with a uniform wind (steady + gust + swell integrated as one CPU scalar per frame), removing most per-flake CPU sim and uploads.
- For the nearby layer, use **hybrid launch records**: CPU simulates only flakes near a ledge/pile/pointer (or all flakes if cheap) and the GPU extrapolates from the last record. When the CPU changes a flake's trajectory (pointer push, wind gust crossing a threshold, landing), it rewrites that flake's 32-byte record with `origin = current position`, `t0 = now`, `velocity = current velocity`; between rewrites the vertex shader integrates in closed form.

**Closed-form trajectory matching the current sim** (the sim relaxes velocity exponentially toward `v_term = wind*parallax + flutter`):
```
dt = max(time - t0, 0)
e  = exp(-k * dt)
pos(t) = pos0 + v_term * dt + (v0 - v_term) * (1 - e) / k + flutter_offset(t)
theta(t) = theta0 + omega * dt
```
For pure ballistic motion this reduces to `pos0 + v0*dt + 0.5*a*dt²`; cppstories gives that formula as the canonical stateless example [read]. Flutter is already a sum of two sines, so it is closed-form: `A1*sin(w1*t + p1) + A2*sin(w2*t + p2)`.
- **Turbulence/wind is the obstacle**: the current sim samples two 3D value-noise fields at the flake's position every step; that is a spatial field, not a function of time alone, so it has no exact closed form. Options: (a) keep turbulence only in the CPU layer; (b) in the vertex shader evaluate the wind at the predicted position and do 2–3 fixed-point iterations `p = p0 + ∫v(p, t)dt` (approximate, deterministic, cheap); (c) CPU relaunches records every N frames with a fresh local wind estimate (N=2–5). State the approximation in code comments.
- **Collisions**: the CPU is already the owner of the height field. Each frame evaluate the closed form for each flake that is within a band above any pile top (e.g., `y > min_pile_top - 200 px`) and test `y >= surface_height(x)`; on landing, remove/compact the instance and add the 7-tap landing kernel to the pile. That is 150–1000 cheap evaluations per frame; the GPU never needs to read back.

**Compute-shader alternative.** Full GPU state in storage buffers (double-buffered), collision against a height texture, GPU sort, indirect draw. Bevy Hanabi and Wicked Engine do this [read]; it is the right tool for millions of particles, but it needs compute (not GLES 3.0/WebGL2), readback or GPU-side pile accumulation, and iced's shader `Primitive::prepare` gives you **no encoder** — you can only dispatch compute in `render()` (which gets an encoder) before your render pass, or submit a separate encoder in `prepare()`. For 150–6000 2D flakes this is far more machinery than the problem needs.

**Prior work and measured results.**
- **Latta 2004** ("Building a Million-Particle System", GDC/Game Developer): stateless vs state-preserving; state-preserving stores positions in float textures, double-buffered, integrates in fragment shaders; reports up to **1 million particles real-time** on 2004 PC hardware for simple effects and **512×512 (262k) with full features**; GPU bitonic sort needs ~210 passes over a 1024² texture, spread over ~50 frames (4 passes/frame); heightfield collision uses 3 height samples to derive a normal; textures cannot be switched per particle, so an atlas is required [read].
- **Drone 2007** ("Real-time particle systems on the GPU in dynamic environments", SIGGRAPH 2007 courses, pp. 80-96, DOI 10.1145/1281500.1281670, Microsoft): only bibliographic metadata and DOI were accessible; ACM full text was blocked. I could not verify its techniques or numbers [abstract].
- **Smash/Fairlight** ("A thoroughly modern particle system", 2009; "Agenda circling forth", 2010): a stateful DX9 GPU particle system holding a 1024×1024 position/attribute buffer (1M particles); "between 4 and 16 million is workable already on a top end GeForce"; incremental GPU sort at **24 passes/frame** over ~10 frames; a spawn-position texture trick for emission; curl noise for fluid-like motion; signed-distance-field collision; 100k particles ran on a laptop GeForce 8400 [read].
- **Shamans** (iPad game postmortem): "The particle system is 'stateless'. Each effect is defined by a pure function of time ... This allows each particle to run entirely in parallel, and for the system to run on the GPU"; every iPad since iPad 2 at 60 fps [read]. No per-particle upload numbers.
- **cppstories** (2014–2015): stateless = "just start values", update buffer only when a particle is born/dies; state-preserving needed for advanced effects. Their CPU particle renderer with triple-buffered persistent mapped VBOs gets **70–80 fps at 500k particles** (AMD HD 5500) and **30–45 fps at 1M**; 100k particles = 8 floats × 4 B × 100k = **3.2 MB/frame** uploaded, 500k = 15 MB/frame [read].
- **Bevy Hanabi**: compute-shader GPU particle system for Bevy, storage buffers, minimal CPU intervention, WebGPU-only on wasm [read]. **Wicked Engine**: compute-shader particle system with emit/simulate/sort/depth-collision/SPH passes and indirect draw/mesh-shader culling [read]. **bgfx** example 32-particles is the old way: CPU simulation, transient vertex buffers rebuilt every frame, `qsort` per frame; example 24-nbody updates instanced particles with compute [read].

**Fit for this program.** At the default 150 flakes the CPU sim is small; the big CPU cost is iced/overlay plumbing, not simulation. The stateless/hybrid design is worth doing if (a) intensity 10 (up to 6000 flakes) makes CPU sim/upload measurable, or (b) you move rendering to the shader widget and want per-frame CPU near zero: a 32-byte launch-record buffer plus a 16–32-byte globals write per frame. Pure stateless should be limited to the distant/background layer; the interactive foreground needs CPU collision. **Effort:** medium. **Risks:** popping when CPU↔GPU handoff differs; wind turbulence approximation; determinism across `f32` exp/sin on different GPUs (keep CPU oracle in `f64` but compare with a tolerance, or use the same `f32` formulas).

---

### 5. Overdraw and fill-rate: the full-screen transparent surface and compositor blending dominate; tight sprite hulls only matter at high flake counts

**Budget for a mostly empty 1920×1080 RGBA8 surface** (**own calculation**, 4 B/px, 60 fps):
- One full-surface write or read = 1920×1080×4 = **8.29 MB**; at 60 fps = **0.50 GB/s**.
- App side per frame: iced's initial `LoadOp::Clear` (fast clear to transparent black `(0,0,0,0)` is the best case for DCC/CCS) + one full-screen write (0.5 GB/s). If the triangle pass does `LoadOp::Load`/`StoreOp::Store` on a tile-based GPU, add a full read+write (~1 GB/s); on desktop immediate-mode GPUs a Load pass only touches pixels actually written.
- Compositor side: read overlay (0.5) + read desktop/backing store (0.5) + write blended output (0.5) ≈ **1.5 GB/s**, plus scanout. Total order **2–3 GB/s**, i.e. **~4–6 %** of the 51.2 GB/s of dual-channel DDR4-3200 (3200 MT/s × 8 B × 2 = 51.2 GB/s; own arithmetic from DDR4 transfer rate). At 3840×2160 it is 4×: **~8–12 GB/s ≈ 16–24 %** of shared memory bandwidth, which is why a 4K transparent overlay is not free even when it is 99 % transparent.
- Flake fill: 150 sprites × 32×32 px = 0.15 MP/frame ≈ 0.04 full screens; with blending (read+write) ~0.3 GB/s, negligible. **6000** sprites × 32×32 = 6.1 MP ≈ 3 full screens → ~12 GB/s read + 12 GB/s write if every pixel blends, which is significant on an iGPU. Rotated axis-aligned bounding boxes double the area at 45°; large bokeh (64×64 = 4× area) and 6000 flakes make tight rotated quads and small sprite sizes matter.
- Pile: one quad per 8 px segment only shades its 8 px × height area, so fill is modest (e.g., 240 × 8 × 300 = 0.58 MP), but the **draw-call/scissor/uniform overhead** is per segment; a single heightfield quad has the same fill with 1 draw call and can scissor to the pile bounding box.

**Hardware facts.**
- AMD DCC is lossless block-based colour compression on GCN 1.2+/APUs; clears to all 0.0/1.0 are fastest; avoid partial-channel writes (they force read-decompress-modify-write); shader-readable targets compress less; MSAA depth targets compress worst; writing all channels is best; copy/UAV usage can disable compression [read: GPUOpen "Getting the Most Out of Delta Color Compression"]. Clearing to transparent black `(0,0,0,0)` is exactly the recommended clear value.
- Intel's Vulkan driver has colour compression too; Mesa's ANV docs expose `INTEL_DEBUG=noccs` to disable compression and `noccs-modifier` for shared modifiers, i.e. CCS is on by default [read: Mesa ANV docs]. I could not find a detailed Intel CCS "dos and don'ts" page that was reachable.
- `LoadOp::Clear` is cheaper than `Load` primarily on tile-based/mobile hardware because it avoids loading tile memory; `StoreOp::Discard` is faster when the attachment is not read again (`wgpu-types-27.0.1/src/lib.rs:4715-4729, 4754-4768`). Here the surface *is* read by the compositor after present, so `Store` is required; `Clear` is still the right load op.
- GPU Gems 3 ch. 23 ("High-Speed, Off-Screen Particles", Cantlay): on a GeForce 8800 GTX at 1600×1200, 46.9 M particle pixels → **25 fps** high-res vs 2.9 M particle pixels at 4×4 → **61 fps**; a 2×2 low-res buffer gives 46 fps vs 25 high-res with a 73-instruction shader; the chapter explicitly says the technique is "less well suited to particles with high image frequencies, such as flying rock debris" [read]. Snow crystals and user images are high-frequency, so a half/quarter-res particle buffer is **not** appropriate for the main flakes (it could only be considered for a soft distant bokeh layer).
- Scissoring: iced sets one scissor per triangle mesh (full frame for pile meshes) and one scissor for the whole image draw (layer bounds); per-sprite scissoring would require splitting draws and is not worth it. A custom shader can scissor the pile quad to its bounding box and keep everything else in one pass; the biggest win is not having extra `Load/Store` passes.
- Damage tracking: `iced_wgpu` has no damage tracking (only `iced_tiny_skia` uses `iced_graphics/src/damage.rs`); `layershellev` only exposes `refresh()` which calls `wl_surface.damage(0, 0, w, h)` for the whole surface (`layershellev-0.19.1/src/lib.rs:733-739`). A raw sctk client could try `wl_surface.damage_buffer` for changed flake rects, but with a multi-buffered swapchain the new buffer must still contain correct pixels everywhere the compositor might later sample; this is only simple with a persistent single buffer or full redraw. Not available through iced_layershell.

**Are tight sprite hulls worth it?** For 150 small sprites, no (fragment work is <1 % of the surface/compositor budget). For thousands of large/rotated sprites on an iGPU, yes: use a 4-vertex rotated quad (rotation in the vertex shader) instead of iced's rotated AABB, and prefer procedural SDFs (no texture fetch, crisp at any scale) or a mipmapped array texture for user images. A cheap fragment shader (one texture fetch or ~20–40 ALU) is preferable to a long procedural crystal SDF at 6000 flakes; measure both.

---

### 6. The tiny-skia fallback is currently bypassed by llvmpipe, and the shader widget draws nothing under tiny-skia

**What.** iced 0.14's fallback compositor tries `wgpu` first and only tries `tiny-skia` if wgpu compositor creation returns an error (`iced_renderer-0.14.0/src/fallback.rs:267-329`). `iced_wgpu::window::Compositor::request()` calls `instance.request_adapter(...)` without rejecting `DeviceType::Cpu` (`iced_wgpu/src/window/compositor.rs:84-94`). wgpu-core sorts CPU adapters last (`instance.rs:518-531`) but still selects one if it is the only compatible adapter. So on a VM/no-GPU machine with Mesa's `lavapipe`/`llvmpipe` Vulkan driver installed, iced uses **software Vulkan** rather than tiny-skia. Open PRs #3365 ("Reject software wgpu adapters to allow renderer fallback") and #3011 ("Fallback to software renderer if wgpu uses CPU renderer") target exactly this and are not in 0.14.0; iced #3554 lists "wgpu on llvmpipe blocks the software fallback" as a still-open tiny-skia issue. Additionally, under the tiny-skia renderer, `shader::Shader` compiles (the fallback renderer implements `primitive::Renderer`) but logs `"Custom shader primitive is not supported with this renderer."` and draws nothing (`fallback.rs:437-456`).

**Recipe.** Before `.run()`:
- If you want a hard guarantee of the CPU renderer when no hardware GPU is present, detect the condition yourself (e.g., no `/dev/dri/renderD*` node or a quick hardware-adapter probe) and set `ICED_BACKEND=tiny-skia` (accepted names: `"tiny-skia"` / `"tiny_skia"`, `iced_tiny_skia/src/lib.rs:441-450`; `wgpu` is the other). Or vendor/patch `iced_wgpu` to reject `adapter.get_info().device_type == DeviceType::Cpu` (the logic of PR #3365).
- Keep the `canvas` rendering path for tiny-skia and switch the `view` to the `Shader` widget only when wgpu is actually in use (check the env/backend or probe the adapter at startup). Do not rely on the shader widget to fall back.
- Note `ICED_BACKEND=wgpu,tiny-skia` still picks wgpu if llvmpipe succeeds; only `ICED_BACKEND=tiny-skia` forces software.

**Effort:** low–medium. **Risks:** heuristic detection; `ICED_BACKEND=tiny-skia` also disables wgpu for users who do have a GPU if over-applied.

**Sources:** `iced_wgpu/src/window/compositor.rs:84-94` [read], `iced_renderer/src/fallback.rs:267-329, 437-456` [read], `iced_tiny_skia/src/lib.rs:441-450` [read], iced PR #3365 [read], PR #3011 [read], iced #3554 [read].

---

### 7. iced_layershell/wgpu knobs, memory and startup: what is fixed, what is env-only, and what iced allocates per surface

**What is fixed in iced 0.14.0:**
- `desired_maximum_frame_latency: 1` hardcoded (`iced_wgpu/src/window/compositor.rs:336`). wgpu docs warn that 1 gives lowest latency but can cause CPU-GPU serialisation at `get_current_texture` on backends that cannot wait on present (`wgpu-types/src/lib.rs:5764-5785`, wgpu #2869). Not configurable without patching iced.
- `present_mode: AutoVsync` by default (`iced_wgpu/src/settings.rs:32-40`), which selects `FifoRelaxed` then `Fifo` (`wgpu-types/src/lib.rs:5470-5476`). `iced_layershell` sets `vsync: true` via `..Default::default()` (`build_pattern/application.rs:604-613`; `iced_graphics/src/settings.rs` maps true→AutoVsync).
- `backends: Backends::all()` (`settings.rs:34`); `memory_hints: MemoryHints::MemoryUsage` (`compositor.rs:171`); `required_features: Features::empty()` (`:169`); `max_bind_groups: 2` (`:156`); `max_non_sampler_bindings: 2048` (`:157`).
- Surface configure only when physical size/scale changes (`iced_layershell/src/multi_window.rs:530-547`), avoiding wgpu #11502's per-call swapchain rebuild.
- **Per-window memory:** `iced_layershell` calls `compositor.create_renderer()` for every surface (`multi_window/window_manager.rs:100-101`). `iced_wgpu::Renderer::new` creates a fresh `image::Cache` per window (`lib.rs:91-115`), which immediately allocates a **2048×2048 RGBA8 atlas = 16 MiB** (`image/atlas.rs:13-14, 63-74`), a 2 MiB staging belt (`image/cache.rs:41`), a 100 KiB staging belt (`lib.rs:126-128`), and spawns an image worker thread (`image/cache.rs:431-456`, 4 MiB belt when used). Two monitors ⇒ two atlases (32 MiB) and two worker threads; three ⇒ 48 MiB. Only the pipelines and `primitive::Storage` are shared (`engine.rs:18, 46`).
- Startup: iced_wgpu eagerly creates quad, text (cryoglyph atlas starts at 256²), triangle, and image pipelines in `Engine::new` (`engine.rs:25-61`), and `Compositor::request` enumerates adapters (logging them at Info level). Real iced+Wayland+NVIDIA startup reported ~1.5 s vs tiny-skia instant (wgpu #9912). A 2023 benchmark of older iced measured ~230 ms startup and a 17 MB binary (Kalbertodt) — different iced version, use only as order of magnitude.

**Env-only knobs you can set from code before `.run()`:** `WGPU_POWER_PREF` (`low`/`high`/`none`), `WGPU_BACKEND` (`vulkan`, `gl`/`gles`/`opengl`, comma list; read in `compositor.rs:275-277` via `wgpu::Backends::from_env`), `ICED_PRESENT_MODE` (`vsync`, `no_vsync`, `immediate`, `fifo`, `fifo_relaxed`, `mailbox`; `iced_wgpu/src/settings.rs:53-79`), `ICED_BACKEND` (`wgpu`, `tiny-skia`, comma candidates; `iced_renderer/src/fallback.rs:276-280`). Same `unsafe { std::env::set_var }` rule as finding 1.

**Present modes (Wayland/Vulkan):**
- `Fifo` (default/AutoVsync): queue ~3 frames, blocks `get_current_texture` when full, no tearing, supported everywhere.
- `Mailbox`: single-frame queue that replaces the queued frame; supported on Wayland/Vulkan; no tearing; lowest latency without tearing, but can render faster than refresh and **uses more CPU** (wgpu #6932 comment: "Vulkan+Mailbox appears to use way more CPU, seemingly a full core all the time"). For a decoration, stay on Fifo/AutoVsync.
- `Immediate`: tearing; "most platforms except older DX12 and Wayland" (`wgpu-types/src/lib.rs:5525-5532`), so not available on Wayland.
- `FifoRelaxed`: AMD Vulkan only; adaptive vsync (`:5507-5523`).
- `AutoVsync`/`AutoNoVsync` are fallback chains, safe.

**Memory footprint / shrinking it:**
- `MemoryHints::MemoryUsage` is already requested by iced. Per wgpu #9818's measured comment (Intel Arc iGPU, Windows), `Performance` uses 128–256 MiB device blocks while `MemoryUsage` uses 8–64 MiB; switching a desktop app to `MemoryUsage`/`Manual` is the recommended lever. Because iced already uses `MemoryUsage`, the remaining footprint is the 16 MiB atlas per surface, staging buffers, font/text caches, and the Vulkan/Mesa driver's own allocations. On Linux, iced apps have been reported to use "much more memory" with Vulkan than with tiny-skia (Halloy #135, maintainer comment), and iced_layershell apps (ashell) have been reported around 150–200 MB RSS, with one commenter seeing 40–50 MB (ashell #529); that app has many modules, and a bare iced_layershell overlay has not been measured here.
- Limiting backends: `WGPU_BACKEND=vulkan` skips GLES adapter probing (less startup work, avoids EGL warnings); `WGPU_BACKEND=gl` forces GLES and may avoid a broken/CPU-spinning Vulkan driver (wgpu #6338), but the GL backend on Wayland has known surface-capability problems (`wgpu #9912` log: GL adapter "not compatible with surface"; #1787; #4751) and no storage buffers on GLES 3.0. Prefer Vulkan on Linux.
- Pipeline cache: wgpu 27's `PipelineCache` (`api/pipeline_cache.rs`) currently works **only on Vulkan** and requires `Features::PIPELINE_CACHE`; `create_pipeline_cache` is `unsafe` and data must come from `get_data()` for the same adapter key (`util::pipeline_cache_key`). iced requests `Features::empty()` and passes `cache: None` to all pipelines, so it cannot be used from a shader widget. On desktop Linux Mesa/RADV maintains its own on-disk shader cache, so the benefit is small; on Android/GLES it could matter if you own the device.
- Reducing per-surface memory (without replacing iced) is not possible: the 16 MiB atlas and worker thread are created per renderer; one surface per physical monitor is already the minimum for a full-screen overlay. Sharing one surface across monitors would require an app-level change to a single oversized surface or a custom renderer.

**Sources:** `iced_wgpu/src/window/compositor.rs:155-172, 275-277, 328-337`, `settings.rs:32-79`, `image/atlas.rs:13-14, 63-74`, `image/cache.rs:41, 431-456`, `engine.rs:25-61` [read]; `iced_layershell/src/multi_window.rs:530-547`, `window_manager.rs:100-101` [read]; `wgpu-types/src/lib.rs:5469-5560, 5764-5785, 1425-1451, 4715-4768` [read]; wgpu #9818, #9912, #6932, #6338, #11502, #1787 [read]; iced #3554, #3143, #2810 [read]; Halloy #135 [read]; ashell #529 [read]; Kalbertodt 2023 [read].

---

### 8. Replacing iced with smithay-client-toolkit + wgpu (or raw GLES): what it buys, what it costs, and what evidence exists

**Evidence that iced/iced_layershell costs real CPU and memory:**
- iced_layershell #159: an app-launcher example used **6–20 % CPU**; the event loop had a fixed 1 ms/2 ms dispatch timeout, and mouse motion spiked to ~50 %; after fixes it was still ~10 %; the reporter's profiler showed the timeout loop, not GPU work. The current `layershellev` 0.19.1 computes a dynamic dispatch timeout from pending refresh deadlines (`layershellev/src/lib.rs:3032-3046`, `refresh_timeout` 783-808) and sleeps when idle, so the old busy-spin is fixed — but the redraw work remains.
- iced #2616: 10–25 % CPU and 4–6 ms render times on mouse movement in simple examples on Wayland/sway/radv, while RenderDoc showed GPU time 0.0005 ms/frame — the cost is CPU-side; still reported on 0.14 in 2026.
- Halloy #2344 (iced 0.15-dev): **8–9 ms CPU per UI rebuild on a Ryzen 7950X**; a 1 s tick caused 3.2 % of one core; wgpu present/draw was 9 % of main-thread samples; iced re-runs `view`, layout, text shaping and a wgpu present after any update even when nothing changed. That app is text-heavy, so 8–9 ms is not representative of a single canvas, but it shows where iced's per-update cost lives.
- iced #2558: 170 % CPU for hello-world on Wayland vs ~0 % on X11; the reporter traced it to winit's Wayland event loop (`loop_dispatch`/`wl_display.sync` feedback), a reminder that Wayland event-loop plumbing matters.
- iced_layershell 0.19.1: every app message causes `request_refresh_all(NextFrame)` and a rebuild of every surface (`multi_window.rs:954-997`), plus each tick runs `ui.update` on every surface even with no events; `window::frames()` on N surfaces produces N `RedrawRequested` broadcasts → N `Tick` messages per frame (each calling the app `update`, i.e. N sim steps), whereas `time::every` produces one.

**What a raw sctk + wgpu client buys:**
- No `Element` tree, no `view`/layout, no `UserInterface`, no iced image atlas/worker thread, no per-frame 88-byte image instances, no staging-belt round trip.
- Full control of `SurfaceConfiguration`: format (pick sRGB or not), `CompositeAlphaMode::PreMultiplied` (what iced's real Wayland log selected), present mode, `desired_maximum_frame_latency`, and `PowerPreference::LowPower` directly.
- A minimal frame loop: frame callback → draw (one pipeline, one instance buffer) → `wl_surface.attach/commit` via wgpu present; sleep when idle. No UI rebuild when only animation time changes: you can write 16–32 bytes of globals per frame.
- One pipeline and one 16 MiB atlas (if you need textures at all; SDFs need none) instead of per-surface iced renderers; no clipboard/IME/text machinery.
- Raw GLES via `wayland-egl` + `khronos-egl` (as wpaperd does) avoids wgpu's Vulkan startup/adapter enumeration entirely and can be smaller, but you write EGL config/swapchain/damage and GLSL yourself, and you lose wgpu's backend abstraction and iced's tiny-skia fallback.

**What it costs / what you must reimplement:** layer-shell surface creation per output, anchors/exclusive zone/keyboard interactivity none/empty input region (click-through), output hotplug and per-output scale factor, `wl_surface.frame` pacing, fractional/HiDPI scaling, multi-monitor surface lifetime, image loading and atlas/mipmap upload, a CPU fallback (wl_shm/softbuffer + your own rasterizer or keep a tiny-skia dependency), and error handling on compositor restart. Reference size: `phisch/layer-shell-wgpu-egui` is a working sctk + wgpu layer-shell backend for egui at roughly 500 lines of Rust across a few files (GitHub detects no license; treat as all-rights-reserved, read only, do not copy) [read]. `wpaperd` (GPL-3.0+) is a sctk + `wayland-egl`/`khronos-egl` GLES wallpaper daemon that advertises "easy on resources (low CPU and memory usage)" but gives no numbers [read]. `swww` (GPL-3.0) uses its own `waybackend` Wayland client (the daemon manifest has no wgpu/EGL dependency; rendering path not verified); its README claims lower CPU and significantly better memory than `oguri` for animated wallpapers, no numbers [read]. `MalpenZibo/iced_layershell` (not the crate this project uses) is a newer sctk 0.20-based iced 0.14 backend that advertises "zero idle CPU", blocking event loop, frame-synced rendering, multi-surface, and is tailored to ashell (MIT, version 0.6.2 in its manifest) [read]; it could be a middle ground (lighter event loop, same iced renderer/widget costs).

**Measured comparison?** I did **not** find a published measurement of an iced_layershell overlay versus a hand-written sctk+wgpu or raw-GLES overlay. The numbers above are the closest evidence; any claim that replacing iced cuts CPU from 6–7 % to <1 % is an **estimate**, not a measurement. What is source-backed: iced's per-update rebuild + iced_wgpu per-frame image staging + per-window atlas/worker + iced_layershell's all-surface refresh on messages are real and absent in a raw client. What is also source-backed: wgpu device creation/adapter enumeration itself can cost ~1.5 s on some Wayland+NVIDIA systems (#9912), so a raw sctk+wgpu client would still pay much of that startup unless it also restricts adapters/backend or uses GLES.

**Expected effect (estimate):** removing iced's UI/rebuild and image pipeline could remove a large part of the measured 6–7 % CPU of the current app, but the sim, the compositor's full-screen blend, and wgpu present remain. Startup could improve from ~1.5 s (on the bad NVIDIA case) to whatever wgpu init costs; memory could drop by tens of MiB (no iced atlas per surface, no iced_wgpu text/worker machinery). **Effort:** high (several hundred to ~1000 lines plus fallback). **Risk:** losing multi-output/scale/click-through plumbing that iced_layershell already solved; a subtle Wayland bug can make the overlay steal input or fail on hotplug.

---

## 2. Details

### 2.1 One frame today: tick → update → view → layout → draw → prepare → encode → submit → present

**The loop, with exact locations (all in `iced_layershell-0.19.1`, `layershellev-0.19.1`, `iced_wgpu-0.14.0`, `iced_runtime-0.14.0`):**

1. **Tick source.** Default config `fps = 60` uses `iced::time::every(1/fps).map(Message::Tick)`; `fps = 0` uses `window::frames().map(Message::Tick)` (`src/app.rs:481-498`). `window::frames()` is `event::listen_raw` matching `Event::Window(RedrawRequested(at))` (`iced_runtime/src/window.rs:208-213`). Messages travel through `IcedProxy` to a calloop channel.
2. **Event-loop wake.** `layershellev/src/lib.rs:3032-3046`: `dispatch(timeout)` with `min_dispatch_timeout()` computed from per-window refresh deadlines (`refresh_timeout`, `:783-808`). When idle with no pending refresh, timeout is `None` and the loop blocks on the Wayland fd / channel (no busy spin in 0.19.1). When a message arrives, the iced_layershell handler runs.
3. **Dispatch/update.** `multi_window.rs:900-998` (`handle_normal_dispatch`): when messages are non-empty, it loops over **every** window and calls `ui.update(window_events, cursor, renderer, clipboard, messages)` (the `continue` at `:919` only skips when both window events and messages are empty). Then `ev.request_refresh_all(RefreshRequest::NextFrame)` (`:955`), `extract_all()` all UI caches, `update(application, ...)` → app `update` (`Message::Tick` → `app.tick(now)` → sim step), then `user_interfaces.build(...)` for **every** window (`:975-985`).
4. **View and layout.** `build` calls `application.view()` and `root.layout(...)` (`iced_runtime/src/user_interface.rs:93-117`). Layout always runs; there is no memoisation of the root layout across `build`s. For the snow app, `view` returns a `Canvas` borrowing the scene; cheap, but it still allocates an element tree and layout nodes per surface per tick.
5. **Refresh/present.** The layershell loop's `process_window_state` calls `take_present_slot()` when the unit has a pending refresh and a frame callback is available (`layershellev/src/lib.rs:2990-3018, 810-840`); the handler calls `handle_refresh_event` (`multi_window.rs:416-601`). It:
   - pushes a synthetic `Event::Window(RedrawRequested(Instant::now()))` into the local events list (`:515-517`),
   - calls `ui.update(&events, ...)` (`:520-526`) — widgets see the redraw event,
   - calls `ui.draw(&mut renderer, theme, style, cursor)` (`:562-570`) → `Canvas::draw` (`iced_widget/src/canvas.rs:282-311`) → `SnowCanvas::draw`:
     - `piles` cache: `cache.draw(renderer, size, |frame| ...)` returns `Geometry::Cached(Cache)` with the cached mesh when bounds unchanged and cache not cleared (`iced_graphics/src/geometry/cache.rs:76-110`);
     - `Frame::new(renderer, size)` creates a new frame with lyon fill/stroke tessellators and buffers (`iced_wgpu/src/geometry.rs:117-130`);
     - `frame.draw_image(bounds, canvas::Image::new(handle).rotation(..).opacity(..))` per flake/sparkle/debris (`src/render.rs:128-186, 205-255`);
     - `frame.into_geometry()` → `Geometry::Live { meshes: [], images, text: [] }`; `renderer.draw_geometry` pushes an **empty mesh group**, every image, and an **empty text group** (`iced_wgpu/src/lib.rs:865-883`; `layer.rs:219-230, 245-256`);
   - calls `compositor.present(...)` (`:580-588`) → `iced_wgpu/src/window/compositor.rs:218-258`: `surface.get_current_texture()`, creates a texture view, calls `renderer.present(...)`, then `frame.present()`, then `ev.request_next_present` → `wl_surface.frame` callback (`layershellev/src/lib.rs:833-840`);
   - broadcasts `Interaction` events to subscriptions (`multi_window.rs:549-559`) — this is what feeds `window::frames()`.
6. **`Renderer::present`** (`iced_wgpu/src/lib.rs:165-180`) → `draw` (`:134-163`):
   - creates a `CommandEncoder`;
   - `prepare` (`:298-414`): updates text viewport uniform; `layers.merge()`; for each visible layer: `quad.prepare` (none), `triangle.prepare` (the empty group + cached pile), `primitive.prepare` (none today), `image.prepare` (all sprites), `text.prepare` (empty group);
   - `render` (`:417-657`): begins the main pass with `LoadOp::Clear(background_color)` (`:426-456`); draws quads (none); **if triangles non-empty, ends the pass, calls `triangle.render` (its own pass, `LoadOp::Load`/`StoreOp::Store`, `triangle.rs:289-335`), and begins another main pass with `LoadOp::Load`** (`:497-531`); draws primitives (none); draws images (`:629-641`); draws text (`:643-654`);
   - trims: `quad.trim`, `triangle.trim`, `text.trim`, `engine.trim` (→ `primitive_storage.trim`), `image.trim` (clears per-frame groups), `image_cache.trim` (`:149-160`);
   - `staging_belt.finish()`, `queue.submit([encoder.finish()])`, `staging_belt.recall()` (`:172-177`).

**What is allocated or uploaded again each frame (today):**

| Item | Per-frame work | Where |
|---|---|---|
| Element tree + layout | new `Canvas`/widget tree, layout nodes, per surface | `iced_runtime/src/user_interface.rs:93-117` |
| Live canvas `Frame` | new `Frame`: 2 lyon tessellators, `BufferStack`, 4 `Vec`s; one `Image` struct per flake (~40 B + `Arc` handle clone) | `iced_wgpu/src/geometry.rs:117-130`, `iced_core/src/image.rs:14-52` |
| Layer items | 1 empty `triangle::Item::Group`, 1 empty `text::Item::Group`, N images | `iced_wgpu/src/lib.rs:865-883` |
| Image instances | 88 B per image built in `add_instances`; one `Vec<Instance>` per layer; uniform 80 B; both written through the 100 KiB `StagingBelt` | `image/mod.rs:237-340, 620-633`; `lib.rs:126-128, 174-176` |
| Image buffer growth | instance buffer starts at 20 instances, grows to next power-of-two bytes, never shrinks | `image/mod.rs:444-448`, `buffer.rs:52-68` |
| Atlas lookup | per image: `cache.receive()` (channel `try_recv`), HashMap lookup by handle id, `Memory::Device` check | `image/cache.rs:203-270, 384-409` |
| Image groups | nearest/linear `Vec<Group>` cleared each frame and rebuilt (one entry per atlas bind-group change) | `image/mod.rs:237-340, 550-598` |
| Text | empty text group creates a cryoglyph renderer on first frame, prepares/renders empty text each frame | `text.rs:318-430` |
| Triangle | cached pile: no re-upload if version+transform unchanged; empty live group: no vertex data but creates layer buffers on first frame; `triangle.render` opens a pass | `triangle.rs:44-100, 151-214, 289-335` |
| Command/present | new encoder, new render passes, `frame.texture.create_view()` per frame, `wl_surface.frame` request | `compositor.rs:225-241` |
| Staging belt | mapped chunk written, unmapped, copied, remapped after GPU completion; chunk reused | `wgpu-27.0.1/src/util/belt.rs:1-200` |

**What iced's image pipeline does per image (the important numbers):**
- **Atlas**: 2048×2048 RGBA8, `DEFAULT_SIZE = MAX_SIZE = 2048`, **`mip_level_count: 1`** (no mipmaps), `Rgba8Unorm` when `web-colors` (project default) or `Rgba8UnormSrgb` otherwise; `D2Array` view, layers grown by copying the old texture (`image/atlas.rs:13-14, 63-80, 464-...`). All sprites fit in one layer/bind group; >2 MiB images are uploaded asynchronously by a worker thread, smaller ones synchronously on first use (`image/cache.rs:203-270, 235-250`).
- **Instance**: `_center [f32;2]`, `_clip_bounds [f32;4]`, `_border_radius [f32;4]`, `_tile [f32;4]`, `_rotation f32`, `_opacity f32`, `_position_in_atlas [f32;2]`, `_size_in_atlas [f32;2]`, `_layer u32`, `_snap u32` = **88 bytes** (`image/mod.rs:620-633`).
- **Layers/draw calls**: instances are separated into `nearest_instances` and `linear_instances`; groups are split by atlas bind group (`image/mod.rs:237-340`). `Layer::render` sets one vertex buffer, then for nearest: bind group 0 (uniforms + nearest sampler), for each atlas group bind group 1, `draw(0..6, offset..offset+count)`; then linear groups with the linear sampler (`:579-618`). With one atlas and all sprites on the default `FilterMethod::Linear` (`iced_core/src/image.rs:232-238`), that is **one draw call for all images**, 6 vertices per instance. If any images are `Nearest`, nearest images are drawn first and linear images second (order between filter classes is not preserved). Each instance is a 6-vertex quad; the vertex shader computes the rotated corners' **axis-aligned bounding box**, clips it to `clip_bounds`, and rotates UVs in the fragment shader (`shader/image.wgsl:47-100`), so rotated sprites shade the whole AABB (up to 2× area at 45°). Fragment shader does a rounded-box SDF for AA/border radius and samples the atlas with `textureSample`, returning straight-alpha colour multiplied by AA × opacity (`image.wgsl:107-124`). Blend state is `SrcAlpha / OneMinusSrcAlpha` for colour and `One / OneMinusSrcAlpha` for alpha (`image/mod.rs:165-180`) — i.e. the framebuffer result is premultiplied even though the texture is straight-alpha.
- **`_snap`**: snaps the vertex position to the pixel grid when enabled (`image.wgsl:83-90`); canvas `Image::new` defaults `snap: false` (`iced_core/src/image.rs:41-52`).
- **CPU cost**: for 200 images, 200 HashMap lookups + 200 × 88 B instance writes + 17.6 KB staging-belt copy per frame. This is small (likely tens of microseconds) compared with iced's UI rebuild/event-loop overhead and the compositor's full-screen blend; profile before optimising it in isolation. At 6000 flakes it becomes 528 KB/frame and 6 staging chunks.

**Does iced redraw all surfaces when one changes?**
- When **any app message** is produced (including a timer tick), `handle_normal_dispatch` calls `request_refresh_all(RefreshRequest::NextFrame)` (`multi_window.rs:954-955`), which iterates every layer-shell unit (`layershellev/src/lib.rs:1612-1616`), and rebuilds every window's `UserInterface` (`extract_all` + `build` for all windows, `multi_window.rs:956-985`). So with a tick subscription, **all monitors redraw every frame**, each with its own `Renderer`, atlas, full-screen clear, passes and present.
- When a widget merely requests a redraw without publishing a message (e.g., hover feedback in one window), `handle_ui_state` calls `ev.request_refresh(window.id, ...)` for that window only (`multi_window.rs:1007-1027`).
- `iced_layershell` has an `unconditional-rendering` feature that forces a refresh on every UI state update; the project does not enable it.

**Benchmarks / issues / discussions about iced idle and per-frame CPU:**
- iced #1867 "Excess CPU usage when idle": closed as a wgpu-example issue; the reporter's wgpu `hello-triangle` also kept the CPU busy, and the maintainer attributed it to wgpu, not iced [read].
- iced #81: old issue; iced processed all events and redrew even when unfocused/out of bounds; partially fixed in #84 [read].
- iced #2558: hello-world at 170 % CPU on Wayland vs ~0 % on X11; traced to winit's Wayland `loop_dispatch`/`wl_display.sync` feedback loop [read].
- iced #2616 (open): 10–25 % CPU and 4–6 ms render times on mouse movement on Wayland/sway/radv; RenderDoc GPU time 0.0005 ms/frame; a 2026 comment says it still happens on 0.14 [read].
- iced PR #2662 "Reactive Rendering" (0.14): before it, iced rendered unconditionally on every runtime event, "hundreds of identical frames" on mouse movement; now redraws only when an `update` occurs or a widget requests it. It notes this mainly helps interaction; an app that publishes a Tick every frame still redraws every frame [read].
- iced_layershell #159: 6–20 % CPU for a static launcher; fixed 1 ms timeout loop; mouse motion spiked to 50 %; after fixes ~10 %; root cause was event-loop dispatch cadence and redraws on every mouse event; fixed by PRs #332 and #364 (dynamic timeout). 0.19.1 contains the dynamic timeout [read].
- Halloy #2344: 8–9 ms per UI rebuild on a 7950X; 1 s tick → 3.2 % of a core; wgpu present/draw 9 % of main-thread samples; iced re-runs view/layout/shaping/present after every update; 1.5 GB commit memory vs 40 MB for mIRC (that app has text history/caches; not a snow-overlay number) [read].
- Halloy #135: maintainer states wgpu/Vulkan uses much more memory than tiny-skia on Linux; users saw 85–459 MB on a chat client (mostly text caches); "ICED_BACKEND=tiny-skia" reduces it [read].
- iced ships `benches/wgpu.rs` (Criterion) benchmarking `UserInterface::build` + `draw` + `present` for canvas with 10/1000 rects+text, layered text, dynamic text, advanced shaping at 3840×2160; no published results were found in issues/PRs, but the engineer can run it as a baseline [read].
- Kalbertodt (2023, older iced): startup ~230 ms (window at ~33 ms), input lag 3 frames, resize 12–30 fps, 17 MB binary, measured on X11/NVIDIA [read]. Useful only as an order of magnitude.

### 2.2 The iced 0.14 `shader` widget: exact API, minimal skeleton, limits

**Where the API lives (iced 0.14.0):**
- `iced::widget::shader::{Shader, Program, Primitive, Pipeline, Storage, Viewport, Action}` (`iced_widget-0.14.2/src/shader.rs:1-18`, `shader/program.rs`). `Program` and `Action` are in `iced_widget`; `Primitive`/`Pipeline`/`Storage` are re-exported from `iced_wgpu::primitive` (`iced_wgpu-0.14.0/src/primitive.rs`).
- The `Shader` widget is gated on iced_widget's `wgpu` feature (`iced_widget/src/lib.rs:113-118`), enabled by iced's default `wgpu` feature.

**Trait signatures (exact, 0.14.0):**

```rust
// iced_widget::shader::Program<Message>
pub trait Program<Message> {
    type State: Default + 'static;
    type Primitive: Primitive + 'static;

    fn update(&self, state: &mut Self::State, event: &Event, bounds: Rectangle,
              cursor: mouse::Cursor) -> Option<Action<Message>> { None }

    fn draw(&self, state: &Self::State, cursor: mouse::Cursor,
            bounds: Rectangle) -> Self::Primitive;

    fn mouse_interaction(&self, state: &Self::State, bounds: Rectangle,
                         cursor: mouse::Cursor) -> mouse::Interaction {
        mouse::Interaction::default()
    }
}

// iced_wgpu::primitive::Primitive
pub trait Primitive: Debug + MaybeSend + MaybeSync + 'static {
    type Pipeline: Pipeline + MaybeSend + MaybeSync;

    fn prepare(&self, pipeline: &mut Self::Pipeline, device: &wgpu::Device,
               queue: &wgpu::Queue, bounds: &Rectangle, viewport: &Viewport);

    fn draw(&self, pipeline: &Self::Pipeline,
            render_pass: &mut wgpu::RenderPass<'_>) -> bool { false }

    fn render(&self, pipeline: &Self::Pipeline, encoder: &mut wgpu::CommandEncoder,
              target: &wgpu::TextureView, clip_bounds: &Rectangle<u32>) {}
}

// iced_wgpu::primitive::Pipeline
pub trait Pipeline: Any + MaybeSend + MaybeSync {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue,
           format: wgpu::TextureFormat) -> Self where Self: Sized;
    fn trim(&mut self) {}
}
```

`Primitive::draw`: called inside iced's existing render pass, with viewport set to the primitive's physical bounds and scissor set to the intersection with the physical viewport (`iced_wgpu/src/lib.rs:533-575`). Return `true` if you drew; returning `false` queues `render()`, which is called after iced ends its pass, with the raw `TextureView` and physical clip bounds — you must begin your own pass with `LoadOp::Load` (to preserve what iced already drew), set viewport/scissor yourself, and restore nothing (iced reopens its own pass with Load afterwards, `lib.rs:593-624`). The official example uses `render()` because it needs a depth buffer; for 2D snow use `draw()` and share the pass.

`Primitive::prepare` runs before `draw`/`render`, once per visible primitive per frame, and is where you may allocate/resize buffers and call `queue.write_buffer`. `Pipeline::new` is called once per primitive type per device, lazily on first `prepare`; `Pipeline::trim` is called at the end of every frame via `Engine::trim` (`primitive.rs:90-177`; `engine.rs:70-76`).

**Minimal working skeleton (0.14.0, adapted from the official `examples/custom_shader`):**

```rust
use iced::widget::shader::{self, Viewport};
use iced::{mouse, wgpu, Rectangle};
use std::borrow::Cow;

pub struct SnowScene { /* app-side scene reference or snapshot */ }

impl<Message> shader::Program<Message> for SnowScene {
    type State = ();
    type Primitive = SnowPrimitive;

    fn draw(&self, _state: &(), _cursor: mouse::Cursor, bounds: Rectangle) -> SnowPrimitive {
        SnowPrimitive {
            instances: vec![/* Instance { pos, rot, size, kind, opacity, seed } */],
            bounds,
        }
    }
}

#[derive(Debug)]
pub struct SnowPrimitive {
    instances: Vec<Instance>, // #[repr(C)] Copy + bytemuck::Pod/Zeroable, 32 bytes
    bounds: Rectangle,
}

impl shader::Primitive for SnowPrimitive {
    type Pipeline = SnowPipeline;

    fn prepare(&self, pipeline: &mut SnowPipeline, device: &wgpu::Device,
               queue: &wgpu::Queue, bounds: &Rectangle, viewport: &Viewport) {
        pipeline.prepare(device, queue, viewport, *bounds, &self.instances);
    }

    fn draw(&self, pipeline: &SnowPipeline,
            pass: &mut wgpu::RenderPass<'_>) -> bool {
        if self.instances.is_empty() { return true; }
        pipeline.draw(pass, self.instances.len() as u32);
        true
    }
}

pub struct SnowPipeline {
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    globals: wgpu::Buffer,
    instances: wgpu::Buffer,
    capacity: usize,
}

impl shader::Pipeline for SnowPipeline {
    fn new(device: &wgpu::Device, _queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        // 1) globals uniform: resolution(2), time, scale, ... (<= 64 KiB; iced limits)
        // 2) instance buffer: VERTEX | COPY_DST, 32 B stride, step_mode = Instance
        // 3) bind group layout: group 0 = uniform + height storage/texture + sampler + atlas
        //    (<= 2 bind groups total: iced requests max_bind_groups = 2)
        // 4) render pipeline: vertex = vs_main, fragment = fs_main,
        //    targets = [ColorTargetState { format, blend: Some(PREMULTIPLIED_ALPHA_BLENDING) }],
        //    primitive = TriangleList, depth_stencil = None, multisample = default (1)
        todo!()
    }
}

impl SnowPipeline {
    fn prepare(&mut self, device: &wgpu::Device, queue: &wgpu::Queue,
               viewport: &Viewport, bounds: Rectangle, instances: &[Instance]) {
        // globals: physical size, scale factor, bounds origin/size, time
        queue.write_buffer(&self.globals, 0, bytemuck::bytes_of(&Globals::new(viewport, bounds)));
        let bytes = bytemuck::cast_slice(instances);
        if bytes.len() > self.capacity {
            self.capacity = bytes.len().next_power_of_two();
            self.instances = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("snow instances"), size: self.capacity as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        queue.write_buffer(&self.instances, 0, bytes);
    }

    fn draw(&self, pass: &mut wgpu::RenderPass<'_>, count: u32) {
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_vertex_buffer(0, self.instances.slice(..));
        pass.draw(0..6, 0..count); // 6 vertices generated by vertex_index, count instances
    }
}
```

The official 0.14.0 example is at `examples/custom_shader` (`src/main.rs`, `src/scene.rs`, `src/scene/pipeline.rs`, `uniforms.rs`, `buffer.rs`): `shader(&self.scene).width(Fill).height(Fill)`; `Scene: shader::Program`; `Primitive: shader::Primitive`; `Pipeline: shader::Pipeline`; `prepare` calls `pipeline.update(device, queue, viewport.physical_size(), ...)`; `render` begins its own pass with `LoadOp::Load` and a depth attachment; `queue.write_buffer` updates uniforms and the instance buffer; the instance buffer is resized manually when the count grows (`buffer.rs`). It sets blend `color: SrcAlpha/OneMinusSrcAlpha`, `alpha: One/OneMinusSrcAlpha, Max` (note: the example uses `BlendOperation::Max` for alpha; for premultiplied output use `PREMULTIPLIED_ALPHA_BLENDING`).

**Surface alpha mode and texture format used by iced:**
- `format`: capabilities filtered to formats with no required features; if `GAMMA_CORRECTION` (i.e. `web-colors` off) pick an sRGB format, else a non-sRGB one; fall back to the first format (`compositor.rs:98-141`). With the project's default `iced` features (`web-colors` on), `GAMMA_CORRECTION=false` (`iced_graphics/src/color.rs:19-46`) ⇒ non-sRGB format; a real iced Wayland log in wgpu #9912 shows `format: Rgba8Unorm`.
- `alpha_mode`: prefers `PostMultiplied` if advertised, else `PreMultiplied`, else `Auto` (`compositor.rs:127-137`). The same real log shows `alpha_mode: PreMultiplied`. wgpu docs: `PreMultiplied` = app's RGB already multiplied by alpha; `PostMultiplied` = compositor will multiply RGB by alpha (`wgpu-types/src/lib.rs:5554-5578`). iced's blend equations produce premultiplied RGB (see §2.1); if a driver advertises `PostMultiplied`, iced picks it first, and per wgpu's documented meaning the compositor would multiply RGB by alpha a second time, making semi-transparent pixels more transparent (a white sprite of coverage `a` would composite as `a²`). That is worth verifying on the target compositor with a test gradient; the observed Wayland log picked `PreMultiplied`, which matches iced's output. A custom pipeline cannot change this (no settings hook); it must output premultiplied colour and blend accordingly.
- `present_mode`: `AutoVsync`; `desired_maximum_frame_latency: 1`; surface usage `RENDER_ATTACHMENT` (`compositor.rs:326-338`).
- Because `format` is non-sRGB with `web-colors`, the shader's output values are interpreted as sRGB-encoded; do not convert white/pale blue to linear unless you disable `web-colors` for the whole app.

**Limits of the shader widget in iced 0.14.0 (source-verified):**
1. **Device features are empty.** No push constants (`Features::PUSH_CONSTANTS`), no `f16`, no `FLOAT32_FILTERABLE`, no `DUAL_SOURCE_BLENDING`, no `MAPPABLE_PRIMARY_BUFFERS`, no timestamp queries. Use uniforms, f32, unfilterable-float textureLoad / R16Float, single-source blending.
2. **`max_bind_groups = 2`** on the device (compositor.rs:156; wgpu-core sets device limits to `required_limits`, `device/resource.rs:471`). Design for 2 groups (or 1).
3. **Limits:** default `max_storage_buffers_per_shader_stage = 8`, `max_uniform_buffer_binding_size = 64 KiB`, `max_texture_dimension_2d = 8192`, `max_inter_stage_shader_components = 60`; if the adapter can't do default limits, iced retries with `downlevel_defaults()`: storage buffers 4, uniform binding 16 KiB, texture dim 2048, inter-stage 60 (`wgpu-types/src/lib.rs:782-906`, `compositor.rs:151-163`). `max_color_attachments` 8 default / 4 downlevel; `max_color_attachment_bytes_per_sample` 32. On GLES 3.0, storage buffers are not actually available even if the limit is reported; use textures.
4. **Pipeline storage is global.** `Engine.primitive_storage` is an `Arc<RwLock<Storage>>` shared by every window's Renderer (`engine.rs:18, 46`; `create_renderer` clones Engine, `compositor.rs:294-300`). One `Pipeline` instance per primitive type per process. iced_layershell presents windows one after another (`multi_window.rs:580`), so one shared instance buffer is safe if each surface has one shader primitive; two shader primitives of the same type in one surface would have both `prepare`s run before either renders, overwriting the shared buffer. Per-window resources must be keyed (e.g., by `(physical_width, physical_height)`), but `render()` only receives `clip_bounds` and `&self` — carry the slot/key in the Primitive using an atomic/OnceLock (Primitive must be `Sync`) or key by `clip_bounds` size.
5. **`prepare` has no encoder and `&self`.** You can call `queue.write_buffer` / `queue.write_texture` (ordered before the submit), but cannot use a staging belt with an encoder. `Pipeline` is `&mut` in prepare, so it can lazily create/replace buffers and textures; `draw`/`render` only see `&Pipeline`. **Bind group lifetime:** create bind groups once in `Pipeline::new` (or lazily in `prepare` when a resource is replaced) and store them in the `Pipeline`; `primitive::Storage` never removes pipelines (it only calls `Pipeline::trim` each frame, `primitive.rs:206-241`), so they live for the process. Recreate the bind group whenever you replace the underlying buffer/texture (wgpu bind groups hold strong references, but they still point at the old resource until recreated).
6. **`draw()` shares the pass; `render()` gets a new pass.** iced's pass has no depth/stencil attachment. If you need depth, use `render()` with `LoadOp::Load` and set viewport/scissor to `clip_bounds` yourself (the example does this). If you need compute, dispatch it in `render()` before beginning your render pass (you get the encoder), or submit a separate encoder from `prepare` (ordering is before the frame submit).
7. **Scale factor:** `prepare` gets `viewport.physical_size()`, `viewport.scale_factor()`, `viewport.projection()` (`iced_graphics/src/viewport.rs:11-58`); `bounds` is logical window coordinates multiplied by the layer transformation (`layer.rs:271-281`). In `draw()`, the pass viewport is `bounds * scale_factor` and the scissor is its intersection with the physical viewport (`lib.rs:533-565`). Either work in logical coordinates relative to `bounds` (convert to NDC with bounds size), or convert positions to physical pixels with `scale_factor` and use `physical_size`; do not mix.
8. **Multi-window:** `Shader` widget state is per-window tree state, `Program::draw` runs per window, `prepare` runs per window in sequence; `Pipeline` is shared as above. The official example's single depth texture resized to the last viewport would thrash if two windows with different sizes alternate; key by size.
9. **tiny-skia fallback:** `Shader` compiles when iced has `wgpu-bare` (default) because `fallback::Renderer` implements `primitive::Renderer`; under the tiny-skia secondary it logs a warning and draws nothing (`fallback.rs:437-456`). With a tiny-skia-only build, `iced_widget::shader` is not available (module is gated on `wgpu` feature). Keep the canvas fallback.
10. **No image decoding/caching/atlas for you:** iced's `image` widget atlas isn't accessible from a custom pipeline; upload your own texture(s) in `prepare` (e.g., a `texture_2d_array` with `queue.write_texture` and a small mip-chain blit/generate pass or precomputed mips), or use SDFs for built-in shapes.

**Does it work through iced_layershell?** Yes: `iced_layershell` uses `iced::Renderer` (the fallback wgpu/tiny-skia renderer) and the same `iced_wgpu` engine; `draw_primitive` goes into the window's layers and is prepared/rendered by `Renderer::present` during `handle_refresh_event`. No layershell-specific code is needed. The shader's `prepare` receives the same `Viewport` that iced_layershell builds from the layer-shell surface's physical size and output scale (`window.state.update_view_port(width, height, scale_float)`, `multi_window.rs:438-447`).

### 2.3 One-draw-call design: instance layout, vertex pulling vs vertex buffer, SDF vs atlas, sorting, buffer updates, WGSL

**Instance layout options.**

32-byte CPU-simulated flake (natural alignment, no bit-packing):
```rust
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Instance {
    pos: [f32; 2],     // 0..8   physical px from top-left of the widget bounds
    rot: [f32; 2],     // 8..16  (cos, sin) — precomputed on CPU, no trig per vertex
    size: f32,         // 16..20 half-extent in physical px
    kind: u32,         // 20..24 0=dot,1=soft,2=bokeh,3..=crystal, 0x100+ = atlas layer
    opacity: f32,      // 24..28
    seed: u32,         // 28..32 shape variation / glint phase
}
```
At 6000 flakes this is 192 KB/frame; at 150 flakes 4.8 KB/frame.

16-byte variant (if upload/bandwidth ever matters): `pos: [f32;2]` (8 B), `rot_cos_s16` + `rot_sin_s16` (4 B; angle quantised to 16 bits, error ≤ 0.0055° — plenty), `size_u16` (half-float bits or fixed-point 1/16 px) + `kind_u8` + `opacity_u8` (4 B) = 16 B. Seed can be derived from `instance_index` via a hash in the shader (deterministic), or use two instances per 32 B for large flakes. 16 B × 6000 = 96 KB/frame.

For pure stateless flakes, the static record is instead (32 B):
```rust
struct Launch {
    origin: [f32; 2],     // 8
    velocity: [f32; 2],   // 8
    spawn_time: f32,      // 4
    size: f32,            // 4
    kind_seed: u32,       // 4  kind in high bits, seed in low bits
    parallax: f32,        // 4
}
```
and the per-frame uniform is 16–32 B: `time`, `wind: vec2`, `inv_resolution: vec2`, `scale`, pointer `pos + radius` (if pointer affects background layer, relaunch records instead).

**Vertex pulling vs vertex buffer.**
- *Vertex buffer with `step_mode: Instance`* (recommended): a static `[f32;2]` corner buffer or just `@builtin(vertex_index)`; one 32-byte-stride instance buffer; works on GLES 3.0, WebGPU, and Vulkan; no storage-buffer dependency; `set_vertex_buffer(0, instances)` + `draw(0..6, 0..count)`.
- *Vertex pulling*: bind the instance array as `var<storage, read> instances: array<Instance>` and index with `@builtin(instance_index)`, with no vertex buffer at all (only `vertex_index` for the quad). Slightly less fixed-function state, allows a 16-byte packed array or reading multiple arrays; but requires SSBO support in the vertex stage (not GLES 3.0/WebGL2), and iced's `max_storage_buffers_per_shader_stage` can drop to 4 on downlevel limits. Use it only if you have no GLES fallback, or provide both paths.

**Procedural SDF vs mipmapped atlas.**
- SDFs (in the fragment shader, in the sprite's local `[-1,1]²` coordinates): dot (`1 - smoothstep(1-soft, 1, length(uv))`), soft dot (Gaussian `exp(-k*r²)`), bokeh disc (hard/soft ring), 6-arm crystal (fold by 6-fold symmetry and measure distance to arm segments). Pros: no texture fetch, crisp at any scale, tiny memory, free rotation (rotate `uv` in shader), no atlas bleeding, no mipmap generation. Cons: more ALU at high overdraw; hard to match arbitrary user images.
- Atlas / array texture: one `texture_2d_array<f32>` with one layer per user image (petal, leaf, etc.), mipmaps generated at upload (e.g., render a fullscreen triangle per mip with `textureSampleLevel` or compute; wgpu has no built-in mip generator; `wgpu::util::TextureBlitter` in wgpu 27 only does copies? You can write a tiny mip chain pass). Sample with `textureSample(atlas, samp, uv, layer)` or `textureSampleLevel`; use premultiplied pixels at upload to avoid dark fringes with linear filtering. Mipmaps fix the shimmering that iced's mip-less atlas has when sprites are minified (high DPI or small flakes). Pros: one fetch, exact images. Cons: needs an atlas/array texture and bind group in the same ≤2 groups; layer index in `kind`.
- Hybrid: SDF for built-in snow shapes, array texture for user images (`kind >= 0x100`); both branches in one fragment shader (or two pipelines if you want to avoid branching; one pipeline is simpler).

**Back-to-front ordering.**
- With alpha "over" blending, draw far flakes first. The CPU sim knows a parallax/depth per flake; bucket into e.g. 8–16 depth layers and counting-sort the instance array each frame (O(N), trivial for 6000). One draw call in sorted order.
- If stateless and no per-frame CPU sort is desired: assign each flake a fixed depth bucket at spawn and either (a) draw one call per bucket in back-to-front order (4–8 draw calls, still few), or (b) accept unsorted order for tiny sparse flakes where overlap error is negligible. Sparkles/glints can use additive blending (order-independent) if their look allows it; snow uses premultiplied over.

**Premultiplied alpha.**
- Fragment: `let a = coverage * opacity; return vec4(rgb * a, a);`
- Pipeline: `blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING)` (`color: One / OneMinusSrcAlpha`, `alpha: One / OneMinusSrcAlpha`). This is the correct way to render into a transparent layer-shell surface: RGB is already weighted by coverage, so linear filtering of the target/compositor does not pull colour from transparent black. For an atlas, premultiply image pixels at upload or multiply in the shader before blending.
- iced's own image pipeline uses straight-alpha `SrcAlpha / OneMinusSrcAlpha` with a straight-alpha atlas; a custom pipeline does not have to copy that.

**Buffer update strategies (and the iced constraint).**
- `Queue::write_buffer` (recommended): requires `COPY_DST`; wgpu copies your slice into an internal staging buffer and enqueues a buffer-to-buffer copy (`wgpu #9123` describes the current implementation: staging buffer creation + memcpy + copy). For one 5–192 KB write per frame it is simple, automatically synchronised, and ordered before the next submit. Must be called before the frame's `queue.submit`; `prepare` is the right place.
- `wgpu::util::StagingBelt`: arena of mapped buffers for many small writes (iced uses it for image instances). You cannot use iced's belt from a `Primitive`, and creating your own requires an encoder in `prepare` (not available) and `finish()/recall()` around the submit (not exposed in the widget hooks). Not worth it for one buffer.
- Persistent mapped ring buffer: a buffer created with `MAP_WRITE | VERTEX` is **rejected** by WebGPU validation unless `Features::MAPPABLE_PRIMARY_BUFFERS` is enabled, and iced requests `Features::empty()` (`wgpu-types/src/features.rs:670-689`). A mapped **staging** buffer (`MAP_WRITE | COPY_SRC`) + encoder copy into a `VERTEX | COPY_DST` buffer would work, but `prepare` has no encoder; you could do the copy in `render()` with interior mutability, at the cost of an extra copy and manual ring/fence handling. On an iGPU (UMA) this might save one copy versus `write_buffer`; at these sizes (≤192 KB/frame) the difference is negligible. For stateless particles the per-frame write is only 16–32 B, so `write_buffer` on a uniform is optimal.

**WGSL sketch (flakes + pile in one pipeline; 2 bind groups max):**

```wgsl
struct Globals {
    resolution: vec2<f32>,   // physical pixels
    time: f32,
    scale: f32,
    bounds_origin: vec2<f32>,// logical origin of the widget in window space
    bounds_size: vec2<f32>,  // logical size
    pile_base_y: f32,        // for the pile quad (or per-instance)
    _pad: vec2<f32>,
};
@group(0) @binding(0) var<uniform> g: Globals;
@group(0) @binding(1) var<storage, read> heights: array<f32>; // or texture_2d<f32>
@group(0) @binding(2) var atlas: texture_2d_array<f32>;
@group(0) @binding(3) var atlas_sampler: sampler;

struct Instance {
    @location(0) pos: vec2<f32>,   // physical px relative to widget
    @location(1) rot: vec2<f32>,   // cos, sin
    @location(2) size: f32,
    @location(3) kind: u32,
    @location(4) opacity: f32,
    @location(5) seed: u32,
};

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,             // [-1,1] local sprite coords
    @location(1) @interpolate(flat) kind: u32,
    @location(2) @interpolate(flat) opacity: f32,
    @location(3) @interpolate(flat) seed: u32,
};

const CORNERS = array<vec2<f32>, 6>(
    vec2<f32>(-1.0, -1.0), vec2<f32>( 1.0, -1.0), vec2<f32>( 1.0,  1.0),
    vec2<f32>(-1.0, -1.0), vec2<f32>( 1.0,  1.0), vec2<f32>(-1.0,  1.0),
);

@vertex
fn vs_main(@builtin(vertex_index) vi: u32, inst: Instance) -> VsOut {
    var out: VsOut;
    let c = CORNERS[vi];
    let local = c * inst.size;
    let p = inst.pos + vec2<f32>(
        inst.rot.x * local.x - inst.rot.y * local.y,
        inst.rot.y * local.x + inst.rot.x * local.y,
    );
    // convert widget-local physical px to NDC; viewport is the widget bounds
    let ndc = vec2<f32>(p.x / g.resolution.x * 2.0 - 1.0,
                        1.0 - p.y / g.resolution.y * 2.0);
    out.clip = vec4<f32>(ndc, 0.0, 1.0);
    out.uv = c;
    out.kind = inst.kind;
    out.opacity = inst.opacity;
    out.seed = inst.seed;
    return out;
}

fn dot_sdf(uv: vec2<f32>, soft: f32) -> f32 {
    return 1.0 - smoothstep(1.0 - soft, 1.0, length(uv));
}

fn crystal_sdf(uv: vec2<f32>) -> f32 {
    // six-fold arms: fold angle into one sector, distance to the arm axis
    let r = length(uv);
    let a = atan2(uv.y, uv.x);
    let sector = 6.28318530718 / 6.0;
    let f = abs(fract(a / sector + 0.5) - 0.5) * sector;
    let arm = 1.0 - smoothstep(0.035, 0.07, r * sin(f)); // thin arms
    let core = 1.0 - smoothstep(0.10, 0.16, r);
    return max(arm, core);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    var a: f32;
    var rgb = vec3<f32>(1.0);
    if (in.kind >= 0x100u) {
        let layer = i32(in.kind & 0xFFu);
        let c = textureSample(atlas, atlas_sampler, in.uv * 0.5 + 0.5, layer);
        rgb = c.rgb;
        a = c.a;
    } else {
        switch in.kind {
            case 0u: { a = dot_sdf(in.uv, 0.15); }
            case 1u: { a = dot_sdf(in.uv, 0.8); }
            case 2u: { a = dot_sdf(in.uv, 0.5) * 0.6; }
            default: { a = crystal_sdf(in.uv); }
        }
    }
    a *= in.opacity;
    return vec4<f32>(rgb * a, a); // premultiplied
}
```

For a stateless variant, replace the instance's `pos`/`rot` with a `Launch` record and compute `dt = max(g.time - spawn_time, 0.0)`, `e = exp(-k*dt)`, `pos = origin + v_term*dt + (v0 - v_term)*(1-e)/k + flutter(g.time, seed)`, `rot = vec2(cos(theta0 + omega*dt), sin(theta0 + omega*dt))` in `vs_main`. Keep `k`, `v_term` (or `velocity`) and `theta0/omega` packed into the 32-byte record; if `omega` is derived from `seed` no extra field is needed.

Pile fragment sketch (same pipeline, drawn as one extra instance/quad or a second draw):

```wgsl
fn pile_fs(p: vec2<f32>, pile_x: f32, col_w: f32, base_y: f32, base_idx: u32) -> vec4<f32> {
    let f = (p.x - pile_x) / col_w;
    let i = i32(floor(f));
    let t = f - floor(f);
    let n = i32(arrayLength(&heights));
    let i0 = clamp(i - 1, 0, n - 1);
    let i1 = clamp(i,     0, n - 1);
    let i2 = clamp(i + 1, 0, n - 1);
    let i3 = clamp(i + 2, 0, n - 1);
    let h = catmull_rom(heights[base_idx + u32(i0)], heights[base_idx + u32(i1)],
                        heights[base_idx + u32(i2)], heights[base_idx + u32(i3)], t);
    let surface_y = base_y - h;
    let cov = clamp(surface_y - p.y + 0.5, 0.0, 1.0); // 1px analytic AA
    let depth = p.y - surface_y;
    let shade = smoothstep(0.0, 14.0, depth);
    let col = mix(vec3<f32>(1.0), vec3<f32>(0.80, 0.90, 1.0), shade);
    return vec4<f32>(col * cov, cov);
}
```

(`heights` and `catmull_rom` are the module-scope storage array and helper from the sketch above. `arrayLength(&heights)` returns the whole buffer's length; if the buffer holds several piles, pass each pile's length in the uniform, or pad each uploaded row with two clamped entries at each end and let the CPU pass `base_idx`/`count`. Padding also removes the per-texel clamp branches.)

### 2.4 Stateless / hybrid particles: formulas and prior work (expanded)

**Why a pure stateless snow layer is tempting.** A vertex shader can evaluate 6000 flakes from a 32-byte static record each, with no per-frame buffer upload except a 16–32-byte uniform. On an iGPU, vertex processing of 6000 × 6 vertices = 36k vertex invocations/frame is nothing (sub-0.1 ms); fragment cost is only the sprite area. It eliminates the CPU sim, the per-flake wind noise, and the instance upload. Latta's 2004 result (1M particles stateless/state-preserving on 2004 hardware; stateless alone used in the PS2 geometry unit) and Shamans (stateless pure functions of time on iPad 2+) show the approach scales.

**Why it is not enough for this app.** The current snow interacts with:
- window-top ledges and the ground pile (collision),
- the pointer (radial push + drag),
- gusts and spatially varying turbulence (non-uniform, time-varying acceleration),
- variable dt and melting/repose (pile state).

Latta's caveat is exactly this: stateless particles "can hardly react to a dynamic environment"; "larger effects that require interaction with the environment are less suitable" [read]. Drone 2007 is titled "in dynamic environments" and was a SIGGRAPH course survey on GPU particle systems (metadata only). Smash's 1M-particle system is stateful (texture feedback) precisely because of collisions/forces [read]. Bevy Hanabi and Wicked Engine use compute shaders with persistent GPU state [read].

**Hybrid launch-record design (recommended if you want the GPU to do the bulk).**
- Data per flake (32 B): `origin: vec2`, `velocity: vec2` (or `v_term`), `t0: f32`, `size: f32`, `kind_seed: u32`, `omega: f32`. Static per-type/parallax constants can live in a small uniform array or be derived from `seed`.
- CPU keeps a parallel lightweight array of `{pos, vel, landed}` only for flakes that are candidates for collision (near a pile top or inside pointer radius); for the rest it only stores the launch record and lets the GPU integrate.
- Each frame:
  1. CPU integrates candidate flakes (same formulas as the shader, `f64` or `f32`) and checks landing against the height field.
  2. On landing: push the landing kernel to the pile, mark the record dead (e.g., `size = 0` or `origin.y = -1e9`), compact or swap-remove the instance; optionally spawn a respawn at the top with a new `t0`.
  3. On pointer interaction or a wind regime change: for affected flakes, rewrite the record with current state as new origin/velocity and `t0 = now`; `queue.write_buffer` only those ranges (or rewrite the compact array if simpler).
  4. Per frame uniform: `time`, `resolution`, `scale`, global wind; 16–32 bytes.
- Shader integration for the exponential relaxation model:
  `v(t) = v_term + (v0 - v_term) e^{-k dt}`,
  `p(t) = p0 + v_term dt + (v0 - v_term)(1 - e^{-k dt})/k`.
  For a 2D flake with wind `w(t)` uniform over the screen, `v_term(t) = w(t)*parallax`; if `w(t)` is a sum of a few sines (steady + gust + swell), its integral is closed-form too (integrate each sine term on CPU into a scalar `wind_displacement` uniform, or in shader). Turbulence (spatial noise) cannot be integrated exactly; approximate with 2–3 fixed-point steps or relaunch periodically.
- Pops: when the CPU takes over a flake from the GPU, it must evaluate the same `p(t)` with the same `t0` and constants; when handing back, set `origin = p(now)`, `velocity = v(now)`, `t0 = now`. Because the shader and CPU use the same closed form, there is no visible jump except float rounding (compare with a small epsilon when landing).
- Cost: CPU work proportional to candidate flakes (maybe 5–20 % of the population near ledges/pointer), not all 6000; GPU per-frame upload 16–32 B. Results: Latta's state-preserving 1024² simulation with 4 sorting passes/frame and 1M particles on 2004 hardware; Smash's 1024² stateful system 24 sort passes/frame, 4–16M workable on top-end GeForce; Hanabi/Wicked Engine compute-based.
- At the current default of 150 flakes, the CPU sim is likely not the bottleneck. Measure `app.tick` before adding hybrid machinery; the main win at 150 flakes is moving the draw to one shader primitive. At 6000 flakes (intensity 10), the sim + upload + iced image instances (528 KB/frame) become worth removing.

**Compute shader route (for completeness).** Bevy Hanabi's design: particle effects have a fixed capacity; spawn/init, update, and render are compute/render passes over GPU storage buffers; spawn counts are computed on GPU from rate/dt; attributes are updated by a graph of expressions; render uses instanced quads from a storage buffer. Wicked Engine adds indirect draw, GPU culling, bitonic sort, depth collisions, SPH. Both avoid CPU-GPU sync and readback by keeping everything on the GPU. For this app you'd need to either (a) accumulate landings on the GPU into a height buffer with atomics and only read back rarely (to sync the CPU collision oracle) or (b) accept CPU readback stalls (bad). iced's shader widget has no compute hook in `prepare`; you'd dispatch compute in `render()` before the render pass, and you'd need storage-buffer support (not GLES 3.0). Given the 1D pile model and 150–6000 particles, this is over-engineering; the hybrid launch-record or plain CPU sim + shader render is a better fit.

### 2.5 Pile heightfield: formats, filtering, dynamic offsets (expanded)

- **Texture format rules in wgpu 27** (`TextureFormat::sample_type`, `wgpu-types-27.0.1/src/lib.rs:3263-3295`):
  - `R16Float`, `Rg16Float`, `Rgba16Float`, `R8Unorm`, `Rgba8Unorm(Srgb)`, `Rgb10a2Unorm`, `Rg11b10Ufloat` → `Float { filterable: true }` by default.
  - `R32Float`, `Rg32Float`, `Rgba32Float` → `Float { filterable: false }` unless `Features::FLOAT32_FILTERABLE` is enabled (`features.rs:1450-1459`; supported on Vulkan desktop, DX12, Metal macOS, some GL). iced requests no features, so an `R32Float` texture must be bound as `filterable: false` and sampled with `textureLoad` (or a non-filtering sampler); a filtering sampler on it is a validation error.
  - Storage buffer `array<f32>` has no filtering at all; manual interpolation is required anyway for Catmull-Rom.
- **1D vs 2D**: use a 2D texture of height 1 (`size: (N, 1, 1)`) because WebGPU/WGSL has no 1D textures in wgpu's default feature set? Actually `TextureDimension::D1` exists and `texture_1d<f32>` is valid WGSL, but 2D `(N,1)` is more portable across GLES and avoids 1D texture edge cases. Max width is `max_texture_dimension_2d` (8192 default, 2048 downlevel): at 4 px columns, 1920 px needs 480 texels, 3840 px needs 960, 8K needs 1920 — all under 2048.
- **Upload cadence**: the pile changes at most 4×/s normally, every frame while disturbed. `queue.write_buffer` / `queue.write_texture` only when a dirty flag is set; with a 1D row of 480–960 f32 this is 2–4 KB per update, negligible. If using a storage buffer shared by all piles, keep one buffer with `[pile0..., pile1..., ...]` and upload the whole thing (a few KB) when any pile changes; simpler than sub-range writes.
- **Manual cubic**: Catmull-Rom uses 4 fetches; `textureLoad(t, vec2<i32>(i, 0), 0)` for each; clamp indices (or pad). The derivative for normals:
  `dh/dt = 1.5t²(-h0 + 3h1 - 3h2 + h3) + t(2h0 - 5h1 + 4h2 - h3) + 0.5(-h0 + h2)`; normal in 2D = `normalize(vec2(-dh/dx, 1))` (sign depending on y-down).
- **Dynamic offsets**: if you use one uniform buffer with per-pile params and `has_dynamic_offset: true`, each offset must be a multiple of `min_uniform_buffer_offset_alignment` = 256 B (`Limits::defaults()`, `wgpu-types/src/lib.rs:805`); max dynamic uniform buffers per pipeline layout = 8. Binding size for the dynamic binding should be `size_of::<PileUniforms>()` (not the whole buffer) and `min_binding_size` set accordingly. For a handful of piles, passing `base_index` and geometry in the per-quad instance data is simpler and avoids alignment constraints.
- **Pile shader vs existing quads**: the current quads fade alpha from 0 to white over 1.6 px along the normal, then white to pale blue over 14 px; the heightfield shader reproduces this with a 1 px coverage ramp (`clamp(surface_y - p.y + 0.5, 0, 1)`) and a 14 px depth gradient. The top edge is horizontal in screen space (the height field is a function of x), so the AA distance is simply vertical; for steep slopes, vertical coverage overestimates the horizontal width by `1/cos(theta)` — at a 45° slope the edge is ~1.4 px soft instead of 1 px, acceptable; if not, use `fwidth(h)`/distance-to-curve approximation.
- **Bug relevance**: the reported black lines on large piles at convex kinks are exactly what the separate per-segment quads produce (top vertices displaced along each segment's normal; no shared vertices). A single heightfield quad has one continuous top boundary and one continuous shading function, so the wedge gaps and shading discontinuities disappear. This is independent of MSAA (off).

### 2.6 Overdraw / fill rate / compressed targets (expanded)

- **What a transparent full-screen layer costs**: the app clears and writes a full RGBA8 surface every frame; the compositor then samples that surface and blends it over the desktop for every pixel (it cannot know the alpha is 0 without sampling). The app's own fragment work for sparse snow is small; the compositor's full-screen read+blend+write and the surface write are the dominant GPU/memory cost. At 1080p60, ~2–3 GB/s total (own calculation, §1 finding 5); at 4K60, ~8–12 GB/s. This is consistent with the observation that the current app's CPU is 6–7 % but GPU/compositor cost was never measured — the GPU side is likely non-trivial on 4K/high-scale laptops even though the flakes are tiny.
- **Fast clear / compression**: clear to `(0,0,0,0)` (transparent black) — the best case for AMD DCC and Intel CCS fast clears. Avoid arbitrary background alpha values. One render pass with `LoadOp::Clear` and one with `StoreOp::Store` is the minimum; every extra `LoadOp::Load` pass on a tile-based GPU costs a full tile load/store and may break compression. On desktop immediate-mode GPUs, a `Load` pass only writes touched pixels, but it still adds driver/pass overhead and can affect compression metadata.
- **DCC/CCS specifics**: AMD's article: lossless block compression, transparent/black or white clears are fastest, avoid partial-channel writes, don't flag render targets as shader-readable unless needed, copy/UAV usage can disable compression. Intel: CCS is enabled by default in ANV; `INTEL_DEBUG=noccs` disables it for debugging. Wayland buffer sharing may disable or constrain compression depending on the compositor and modifier negotiation; this is outside the app's control and not measured here.
- **Scissoring and tight hulls**: iced's image draw uses one scissor for all images (full layer bounds), and its vertex shader uses the rotated AABB, so a rotated 32×32 sprite shades up to 2× its area. At 150 flakes this is negligible; at 6000 flakes with bokeh, tight 4-vertex rotated quads reduce fragment work and ROP bandwidth substantially. Per-sprite scissor is not practical (state change per instance); the heightfield pile can be scissored to its bounding box with one call. The empty triangle pass/text pass in iced is a bigger structural cost than sprite hull overdraw at current counts.
- **Low-resolution particle buffer**: GPU Gems 3 ch23's numbers (46.9M px at 25 fps vs 2.9M px at 61 fps on 8800 GTX) are real, but the chapter itself says it is not suited to high-frequency sprites; snow crystals/custom petals are high-frequency. Do not use it for the main layer. It could be considered only for a soft, low-frequency distant bokeh/fog layer, and it adds an extra offscreen pass + composite.
- **MSAA**: project has MSAA off; analytic AA in the shader (coverage ramp / SDF smoothstep) is cheaper than MSAA and works on the transparent surface.

### 2.7 wgpu / iced configuration and memory (expanded)

- **Adapter selection in iced** (`iced_wgpu/src/window/compositor.rs:50-145`): creates instance with `settings.backends` (all, overridable by `WGPU_BACKEND`), requests adapter with `PowerPreference::from_env().unwrap_or(HighPerformance)`, `compatible_surface: Some(surface)`, `force_fallback_adapter: false`; picks format/alpha as above; tries `Limits::default()` then `downlevel_defaults()` with `max_bind_groups: 2`, `max_non_sampler_bindings: 2048`; requests device with `Features::empty()`, `MemoryHints::MemoryUsage`. It does not reject `DeviceType::Cpu` (llvmpipe), and does not prefer the adapter matching the compositor's display GPU beyond `compatible_surface`.
- **`WGPU_POWER_PREF` override from code**: see finding 1. `WGPU_BACKEND` values: `vulkan`/`vk`, `dx12`/`d3d12`, `metal`/`mtl`, `opengl`/`gles`/`gl`, `webgpu`, comma-separated (`wgpu-types/src/lib.rs:304-340`). `ICED_PRESENT_MODE` values in `iced_wgpu/src/settings.rs:53-79`. `ICED_BACKEND` handled by `iced_renderer/src/fallback.rs:276-329` (comma-separated candidates; tries wgpu then tiny-skia for each).
- **Present modes**: see finding 7. For a decoration, `AutoVsync`/`Fifo` is right; `Mailbox` is available on Wayland/Vulkan but can burn CPU; `Immediate` is not supported on Wayland; `FifoRelaxed` is AMD-only.
- **Frame latency**: iced hardcodes `desired_maximum_frame_latency: 1`. wgpu docs: 1 is lowest latency but if the backend cannot wait on present, `get_current_texture` waits for the GPU to finish the previous frame (CPU-GPU serialisation); 2+ is smoother but adds latency. iced_layershell already waits for `wl_surface.frame` callbacks before presenting, so the compositor paces frames; latency 1 is reasonable. Cannot be changed without patching iced_wgpu.
- **Memory footprint**:
  - iced per surface: 16 MiB image atlas (2048² RGBA8), 2 MiB image staging belt (allocated on first image write), 100 KiB renderer staging belt, image worker thread (4 MiB belt when used), 256² text atlases (grow as text is drawn), `MemoryHints::MemoryUsage` device blocks (8–64 MiB), plus driver overhead. Multi-monitor multiplies atlas/worker per surface.
  - wgpu #9818 comment (Intel Arc iGPU, Windows, wgpu trunk): `MemoryHints::Performance` uses 128–256 MiB device blocks; `MemoryUsage` 8–64 MiB; small GUI workloads idle around ~100–200 MiB PrivWS in their harness, with `MemoryUsage`/`Manual` recommended for memory-sensitive desktop apps. iced already uses `MemoryUsage`; further shrinking requires fewer resources (no iced atlas/text/worker), i.e. the shader-only or sctk route, or patching iced.
  - Halloy #135: wgpu/Vulkan uses much more memory than tiny-skia on Linux per the maintainer; ashell #529 reports 100–200 MB RSS for an iced_layershell bar with many modules (not a bare overlay).
  - Backends: `WGPU_BACKEND=vulkan` avoids GLES EGL probing and is the default best path on Linux; GLES on Wayland has surface-capability failures reported in wgpu #9912's log and issues #1787/#4751; GLES 3.0 lacks storage buffers and iced's atlas starts with 2 layers on GL (`atlas.rs:48-53`). Use GL only as a workaround for a broken Vulkan driver (e.g., wgpu #6338's NVIDIA CPU spin).
  - Pipeline cache: `PipelineCache` is Vulkan-only in wgpu 27 and requires `Features::PIPELINE_CACHE`; iced requests no features, so unavailable. Mesa's own disk shader cache handles desktop Linux; not worth patching for this app. If you write a raw wgpu app, request the feature and persist `get_data()` keyed by `util::pipeline_cache_key(adapter.get_info())`.
  - Startup: iced_wgpu creates all four pipelines eagerly and enumerates adapters; wgpu #9912 reports ~1.5 s on iced+Wayland+NVIDIA vs instant tiny-skia. `WGPU_BACKEND=vulkan` may avoid GLES probe time (the log shows EGL initialization attempts); `WGPU_POWER_PREF=low` still enumerates all adapters and can wake a dGPU (comment in #9912).

### 2.8 Replacing iced with sctk + wgpu or raw GLES (expanded)

- **What iced_layershell does for you**: layer-shell surface creation/destruction per output, anchors/size/margin/exclusive zone/keyboard interactivity/input region, output tracking, per-output scale factor, frame callbacks/present pacing, multi-surface management, iced runtime/subscriptions, image loading/caching, text rendering, tiny-skia fallback. Replacing it means reimplementing these; the surface/loop part is a few hundred lines (see `phisch/layer-shell-wgpu-egui`: `src/layer_shell/mod.rs` handles layer surface, frame callbacks, pointer/keyboard, and `src/wgpu_state.rs` configures wgpu with `PresentMode::Mailbox`, `desired_maximum_frame_latency: 2`, `CompositeAlphaMode::PreMultiplied`, `Bgra8UnormSrgb` — GitHub detects no license, read only).
- **What raw GLES buys**: no wgpu/Vulkan adapter enumeration or device object; direct EGL/GLES on the compositor's GPU; `wpaperd` (GPL-3.0+) uses sctk + `wayland-egl` + `khronos-egl` and markets low CPU/memory; `swww` (GPL-3.0) uses its own Wayland client. You must handle EGL config selection for transparency, `wl_egl_window`, buffer age/damage, GLSL shaders, and you lose wgpu's WGSL/backend abstraction and iced's tiny-skia fallback. On a hybrid laptop you choose the EGL device directly, avoiding wgpu's default dGPU selection.
- **What replacing iced buys**: no per-message `view`/layout/rebuild, no iced element tree, no image atlas per surface/worker threads, no 88-byte image instances/staging belt, no extra triangle/text passes, direct control of present mode/latency/power preference/format/alpha, one pipeline and one instance buffer, event loop that sleeps until a frame callback/timer. With a stateless or launch-record shader, per-frame CPU could be just the app sim + a 16–32 B uniform write + submit/present.
- **What is not eliminated**: wgpu device creation/adapter enumeration (up to ~1.5 s on the bad NVIDIA case), compositor full-screen blending, Wayland protocol round trips/frame callbacks, and the simulation if kept on CPU. `iced_wgpu`'s per-window atlas and worker threads are iced-specific and would go away; the compositor blend and scanout remain.
- **Evidence gap**: no measured A/B of an iced_layershell overlay vs an sctk+wgpu or raw-GLES overlay was found. The 6–7 % CPU figure for the current app plus the iced_layershell #159 (6–20 % static launcher) and Halloy #2344 (8–9 ms per rebuild) numbers are the best available; treat any expected saving as an estimate and profile with `perf`/Tracy before committing to a rewrite.

---

## 3. Dead ends and myths

1. **"Low-res offscreen particle buffer will make snow cheap."** GPU Gems 3 ch23's 4×4 low-res gain (25→61 fps at 46.9M particle pixels) is real, but the chapter explicitly says it is not suited to high-frequency particles (rock debris). Snow crystals, petals and custom images are high-frequency; the blur would be visible. Only a soft distant bokeh/fog layer could use it, and the extra pass/composite adds overhead. [read: GPU Gems 3 ch23]
2. **"Persistent mapped vertex ring buffer is the fast path in an iced shader widget."** Without `Features::MAPPABLE_PRIMARY_BUFFERS` (iced requests `Features::empty()`), a buffer with `MAP_WRITE | VERTEX` is not allowed; you'd need a mapped staging buffer + copy in `render()` with manual ring management. For ≤192 KB/frame, `queue.write_buffer` is simpler and fast enough. [read: wgpu-types features.rs:670-689, iced compositor.rs:169]
3. **"R32Float height texture can use a linear sampler."** No: `R32Float` is `Float { filterable: false }` unless `FLOAT32_FILTERABLE` is enabled (not in iced); bind it unfilterable and use `textureLoad`, or use `R16Float` (filterable by default) and still do manual Catmull-Rom. [read: wgpu-types lib.rs:3263-3295, features.rs:1450-1459]
4. **"Stateless pure-GPU particles can replace the CPU snow sim entirely."** Latta: stateless can hardly react to a dynamic environment; collisions/pointer/spatially varying turbulence break the closed form. Use stateless for the distant layer or hybrid launch records; keep a CPU collision oracle (or compute + readback). At 150 flakes the CPU sim is not the bottleneck. [read: Latta 2004]
5. **"The cached pile is one draw call because it is cached."** The cache only avoids re-tessellation/upload; iced still issues one `draw_indexed` and one scissor per gradient mesh, i.e. one per 8 px segment (~240 for 1920 px). The cache can be 4×/s or every frame while disturbed; draw calls happen every frame. [read: iced_wgpu triangle.rs:475-600, project render.rs:80-120]
6. **"MSAA would fix the pile seams."** The seams are geometric gaps between non-shared top vertices and discontinuous shading, not aliasing; MSAA is off and not the fix. A heightfield quad (or shared vertices) is. [read: project brief/source; iced MSAA off]
7. **"tiny-skia is used automatically when there is no GPU."** Only if wgpu compositor creation fails. If llvmpipe/lavapipe is installed, wgpu selects a CPU adapter and iced uses software Vulkan; PRs #3365/#3011 to reject CPU adapters are open, not in 0.14.0. Force `ICED_BACKEND=tiny-skia` if needed. [read: iced compositor.rs:84-94, fallback.rs, PR #3365, #3011, #3554]
8. **"The shader widget works under the tiny-skia fallback."** It compiles in the default dual-renderer build but the secondary renderer logs a warning and draws nothing. Keep the canvas path for fallback. [read: fallback.rs:437-456]
9. **"Use `Mailbox` present mode for a 60 fps overlay."** It is supported on Wayland/Vulkan and lowers latency, but renders as fast as the CPU/GPU can and a wgpu issue comment reports a full core of CPU with Vulkan+Mailbox. For decoration, `AutoVsync`/`Fifo` is right; iced's default is AutoVsync. [read: wgpu-types lib.rs:5469-5560; wgpu #6932 comment]
10. **"Pipeline cache will cut iced's startup."** wgpu 27's `PipelineCache` is Vulkan-only and requires `Features::PIPELINE_CACHE`; iced requests no features. Desktop Mesa already caches shaders on disk. Not worth it unless you own the device. [read: wgpu api/pipeline_cache.rs, features.rs:1089-1097, iced compositor.rs:169]
11. **"`WGPU_POWER_PREF=low` prevents the dGPU from waking at startup."** It selects the iGPU, but wgpu still enumerates adapters (and iced logs all adapters at Info level), which a wgpu #9912 comment says woke the dGPU and added ~1.5 s on NVIDIA+Wayland. The rendering will be on the iGPU, but startup may still touch the dGPU. [read: wgpu #9912 comment; iced compositor.rs:70-78]
12. **"`WGPU_ADAPTER_NAME` selects the GPU in iced."** Only `wgpu::util::init` honors it; iced calls `Instance::request_adapter` directly, so no. Use `WGPU_POWER_PREF` or `WGPU_BACKEND`. [read: wgpu util/init.rs:6-44; iced compositor.rs:84-94]
13. **"Partial damage tracking will make the compositor cheap."** iced_wgpu has no damage tracking; layershellev's `refresh()` damages the whole surface; raw sctk could call `damage_buffer` for flake rects, but with a multi-buffered swapchain the new buffer must still hold correct pixels everywhere the compositor may sample, so partial damage is only straightforward with a persistent buffer or by preserving the old frame. Not a drop-in iced win. [read: layershellev lib.rs:733-739; iced_graphics damage.rs]
14. **"`R16Float` is too imprecise for 300 px piles."** Half float has a 10-bit mantissa; values in [256, 512) have a spacing of 0.25, so at 300 px the quantisation step is 0.25 px (own arithmetic). That is borderline against a 1 px analytic AA edge (up to ~0.125 px rounding error), though visually probably fine. `R32Float` is exact and only 4 B/column (2–4 KB per pile); `R16Unorm` scaled by a known max height would be ~0.005 px but needs a manual scale. Use `R32Float` + `textureLoad` for the simplest exact path. [read: wgpu-types lib.rs:3284-3295; own arithmetic]

---

## 4. Obscure gems

- **Latta 2004 is readable in full on Game Developer** (not just a citation): it contains the stateless vs state-preserving taxonomy, the 1M-particle 1024² result, the 210-pass bitonic sort spread over 50 frames, the heightfield-normal collision trick, the static birth-time/type texture idea, and the particle-index allocation discussion (CPU stack/heap). [read: https://www.gamedeveloper.com/programming/building-a-million-particle-system]
- **Arseny Kapoulkine (zeux), "Particle rendering revisited" (2007)**: a clear description of the static corner stream + per-instance particle stream, 4 vertices per particle vs point sprites, double-buffered dynamic vertex buffers to avoid synchronisation, and platform notes (D3D9 stream frequencies, Xbox 360 vfetch, PS3 frequency divider). The comment thread debates stateless VTF vs state-preserving and notes partial texture updates/sorting difficulty. [read: https://zeuxcg.blogspot.com/2007/09/particle-rendering-revisited.html]
- **Smash/Fairlight's two particle articles** (2009/2010): a stateful 1M-particle DX9 system; 24 sort passes/frame over ~10 frames; a "spawn buffer" trick where only some entries have a valid initial life each frame, giving framerate-independent probabilistic emission; mesh emitters via pre-baked positions; curl-noise fluid; distance-field collision; 4–16M particles workable on top-end GeForce; 100k on a laptop GeForce 8400. [read: https://directtovideo.wordpress.com/2009/10/06/a-thoroughly-modern-particle-system/ and https://directtovideo.wordpress.com/2010/04/19/agenda-circling-forth/]
- **cppstories "Flexible Particle System"** (2014–2015): the stateless/state-preserving comparison and measured persistent-mapped triple-buffered VBO results (500k → 70–80 fps, 1M → 30–45 fps on AMD HD 5500; 3.2 MB/frame for 100k particles). [read: https://www.cppstories.com/2014/04/flexible-particle-system-start/ and https://www.cppstories.com/2015/03/flexible-particle-system-renderer/]
- **Shamans postmortem** (iPad): a shipped game using a stateless particle system defined as pure functions of time, running on GPU, 60 fps on iPad 2+. [read: https://www.jmeiners.com/shamans/]
- **GPU Gems 3 ch. 23** performance table: concrete overdraw/fill numbers and the explicit warning that low-res particle buffers are bad for high-frequency sprites. [read: https://developer.nvidia.com/gpugems/gpugems3/part-iv-image-effects/chapter-23-high-speed-screen-particles]
- **AMD GPUOpen DCC article**: concise "Dos and Don'ts" for compressed render targets (clear to 0/1, write all channels, avoid shader-readable/UAV, MSAA depth). [read: https://gpuopen.com/learn/dcc-overview/]
- **wgpu #9818 comment**: measured `MemoryHints::Performance` (128–256 MiB blocks) vs `MemoryUsage` (8–64 MiB) on Intel Arc iGPU, with concrete PrivWS numbers; explains why iced's `MemoryUsage` choice matters. [read: https://github.com/gfx-rs/wgpu/issues/9818]
- **wgpu #9912**: a real iced 0.14 Wayland log showing adapter order (RTX 5070 discrete, AMD iGPU, llvmpipe), the selected dGPU, GLES EGL warnings, `SurfaceConfiguration { format: Rgba8Unorm, present_mode: AutoVsync, desired_maximum_frame_latency: 1, alpha_mode: PreMultiplied }`, and ~1.5 s startup vs tiny-skia. [read: https://github.com/gfx-rs/wgpu/issues/9912]
- **iced_layershell #159**: a detailed CPU debugging thread (6–20 % CPU, 1 ms dispatch timeout, mouse-motion 50 % spikes) and its fix path (PRs #332/#364); plus the current source's `disable_clipboard()` comment estimating the always-on clipboard thread at ~0.4 % CPU. [read: https://github.com/waycrate/exwlshelleventloop/issues/159]
- **Halloy #2344**: a careful ETW profile of iced's per-update rebuild cost (8–9 ms on 7950X, wgpu present/draw 9 % of samples, view/layout/shaping after every update). [read: https://github.com/squidowl/halloy/issues/2344]
- **iced #3143**: the 0.14.0 dGPU-by-default regression on a hybrid laptop and the `WGPU_POWER_PREF=low` code workaround. [read: https://github.com/iced-rs/iced/issues/3143]

---

## 5. Sources

### Local crate sources (read directly; versions in the cargo registry)
- `iced_wgpu-0.14.0/src/window/compositor.rs` — adapter request/power preference/format/alpha/limits/memory hints/present; lines 50-205, 218-258, 320-339. Docs: https://docs.rs/iced_wgpu/0.14.0/iced_wgpu/window/compositor/index.html [read]
- `iced_wgpu-0.14.0/src/lib.rs` — Renderer::new (staging belt, per-window caches), draw/prepare/render/present, layer ordering, draw_geometry. Docs: https://docs.rs/iced_wgpu/0.14.0/iced_wgpu/struct.Renderer.html [read]
- `iced_wgpu-0.14.0/src/primitive.rs` — Primitive/Pipeline traits, Storage, Instance/BlackBox. Docs: https://docs.rs/iced_wgpu/0.14.0/iced_wgpu/primitive/index.html [read]
- `iced_wgpu-0.14.0/src/image/mod.rs`, `cache.rs`, `atlas.rs`, `raster.rs`, `shader/image.wgsl` — image pipeline, atlas 2048/no mips, 88-byte instance, staging belts, worker, rotated AABB quad, blend state. Docs: https://docs.rs/iced_wgpu/0.14.0/iced_wgpu/ [read]
- `iced_wgpu-0.14.0/src/triangle.rs`, `geometry.rs`, `buffer.rs`, `engine.rs`, `text.rs`, `settings.rs`, `layer.rs` — triangle pass/per-mesh draws, cache upload checks, buffer growth, pipelines, text atlas, present-mode env, layer items. [read]
- `iced_widget-0.14.2/src/shader.rs`, `shader/program.rs`, `canvas.rs` — Shader widget, Program trait, Action, Canvas draw/draw_geometry. Docs: https://docs.rs/iced_widget/0.14.2/iced_widget/shader/index.html [read]
- `iced_graphics-0.14.0/src/layer.rs`, `geometry/cache.rs`, `viewport.rs`, `color.rs`, `settings.rs`, `damage.rs` — layer stack/merging, cache, viewport, gamma correction, vsync, damage (tiny-skia only). [read]
- `iced_renderer-0.14.0/src/fallback.rs` — backend candidates (`ICED_BACKEND`), wgpu→tiny-skia fallback, shader primitive warning. [read]
- `iced_tiny_skia-0.14.1/src/lib.rs`, `window/compositor.rs` — accepted backend names, softbuffer/damage present. [read]
- `iced_runtime-0.14.0/src/user_interface.rs`, `window.rs` — build/layout, `window::frames()`. [read]
- `iced_layershell-0.19.1/src/multi_window.rs`, `multi_window/window_manager.rs`, `build_pattern/application.rs`, `settings.rs`, `lib.rs`, `clipboard.rs` — compositor creation, refresh/present path, all-surface refresh, per-window renderer, settings, disable_clipboard. [read]
- `layershellev-0.19.1/src/lib.rs` — refresh state machine, frame callbacks, dynamic dispatch timeout, request_refresh_all, refresh() whole-surface damage. [read]
- `wgpu-types-27.0.1/src/lib.rs`, `features.rs`, `env.rs` — PresentMode, SurfaceConfiguration/latency, CompositeAlphaMode, MemoryHints, LoadOp/StoreOp, texture sample types, features (FLOAT32_FILTERABLE, PIPELINE_CACHE, MAPPABLE_PRIMARY_BUFFERS, PUSH_CONSTANTS), Limits defaults/downlevel, PowerPreference/Backends from_env. Docs: https://docs.rs/wgpu-types/27.0.1/wgpu_types/ [read]
- `wgpu-core-27.0.3/src/instance.rs`, `device/resource.rs` — adapter sorting by power preference, device limits = required_limits. [read]
- `wgpu-27.0.1/src/util/belt.rs`, `util/init.rs`, `util/mod.rs`, `api/pipeline_cache.rs`, `api/common_pipeline.rs` — StagingBelt, WGPU_ADAPTER_NAME, pipeline_cache_key, PipelineCache (Vulkan-only). [read]
- `wgpu-hal-27.0.4/src/vulkan/conv.rs` — CompositeAlphaMode→Vulkan flags mapping. [read]

### Web sources
- iced #1867 "Excess CPU usage when idle" — https://github.com/iced-rs/iced/issues/1867 [read]
- iced #81 "Increased CPU usage when interacting with other non-iced windows" — https://github.com/iced-rs/iced/issues/81 [read]
- iced #2558 "Very high CPU usage on Wayland" — https://github.com/iced-rs/iced/issues/2558 [read]
- iced #2616 "Very high CPU usage on mouse movement" — https://github.com/iced-rs/iced/issues/2616 [read]
- iced #2810 "WGPU preferring a low power graphics adapter by default" — https://github.com/iced-rs/iced/issues/2810 [read]
- iced #3143 "Iced 0.14.0 used dGPU instead of iGPU by default" — https://github.com/iced-rs/iced/issues/3143 [read]
- iced #3554 "vello_cpu: 14 bugs, parity and performance issues..." — https://github.com/iced-rs/iced/issues/3554 [read]
- iced PR #2662 "Reactive Rendering" — https://github.com/iced-rs/iced/pull/2662 [read]
- iced PR #3033 "Basic Layer Merging for graphics::layer::Stack" — https://github.com/iced-rs/iced/pull/3033 [read]
- iced PR #3365 "Reject software wgpu adapters to allow renderer fallback" — https://github.com/iced-rs/iced/pull/3365 [read]
- iced PR #3011 "Fallback to software renderer if wgpu uses CPU renderer" — https://github.com/iced-rs/iced/pull/3011 [read]
- iced 0.14.0 changelog (PowerPreference HighPerformance #2813, reactive rendering, layer merging, shader Pipeline #2876) — https://github.com/iced-rs/iced/blob/0.14.0/CHANGELOG.md [read]
- iced 0.14.0 `examples/custom_shader` — https://github.com/iced-rs/iced/tree/0.14.0/examples/custom_shader (main.rs, scene.rs, scene/pipeline.rs, uniforms.rs, buffer.rs) [read]
- iced `benches/wgpu.rs` — https://github.com/iced-rs/iced/blob/0.14.0/benches/wgpu.rs [read]
- iced_layershell (waycrate) #159 "iced_layershell: continuously doing something despite nothing changing" — https://github.com/waycrate/exwlshelleventloop/issues/159 [read]
- iced_layershell PR #332 "fix: drive refresh from wayland events" — https://github.com/waycrate/exwlshelleventloop/pull/332 [read]
- iced_layershell PR #364 "perf: use dynamic dispatch timeout instead of hardcoded 20ms" — https://github.com/waycrate/exwlshelleventloop/pull/364 [read]
- Halloy #2344 "Unreasonable high idle CPU usage and history write amplification" — https://github.com/squidowl/halloy/issues/2344 [read]
- Halloy #135 "ram usage (...?)" — https://github.com/squidowl/halloy/issues/135 [read]
- HN comment on Halloy/wgpu memory — https://news.ycombinator.com/item?id=36538287 [read]
- ashell #529 "Ashell memory usage query" — https://github.com/MalpenZibo/ashell/issues/529 [read]
- wgpu #9912 "Slow startup with Wgpu on wayland application" — https://github.com/gfx-rs/wgpu/issues/9912 [read]
- wgpu #6338 "Very High CPU Usage with wgpu >= 0.20.0" — https://github.com/gfx-rs/wgpu/issues/6338 [read]
- wgpu #6932 "Increased input-to-screen latency on vulkan" — https://github.com/gfx-rs/wgpu/issues/6932 [read]
- wgpu #9123 "Speedup data uploads" — https://github.com/gfx-rs/wgpu/issues/9123 [read]
- wgpu #9818 "[meta] GPU memory allocation issues" — https://github.com/gfx-rs/wgpu/issues/9818 [read]
- wgpu #5661 "Alpha_mode in the SurfaceConfiguration does not work." — https://github.com/gfx-rs/wgpu/issues/5661 [read]
- wgpu #11502 "Surface::configure builds a new swapchain on every call..." — https://github.com/gfx-rs/wgpu/issues/11502 [read]
- wgpu #1787 "wgpu examples don't work under Wayland when using OpenGL backend" — https://github.com/gfx-rs/wgpu/issues/1787 [read]
- wgpu #4751 "OpenGL fails to initialize on Nvidia Linux" — https://github.com/gfx-rs/wgpu/issues/4751 [read]
- Lutz Latta, "Building a Million-Particle System", Game Developer/Gamasutra, 2004 — https://www.gamedeveloper.com/programming/building-a-million-particle-system [read]
- Shannon Drone, "Real-time particle systems on the GPU in dynamic environments", ACM SIGGRAPH 2007 Courses, pp. 80–96, DOI 10.1145/1281500.1281670 — https://doi.org/10.1145/1281500.1281670 [abstract] (metadata only; full text paywalled/blocked)
- Smash/Fairlight, "a thoroughly modern particle system" (2009) — https://directtovideo.wordpress.com/2009/10/06/a-thoroughly-modern-particle-system/ [read]
- Smash/Fairlight, "Agenda circling forth" (2010) — https://directtovideo.wordpress.com/2010/04/19/agenda-circling-forth/ [read]
- Arseny Kapoulkine (zeux), "Particle rendering revisited" (2007) — https://zeuxcg.blogspot.com/2007/09/particle-rendering-revisited.html [read]
- Bartłomiej Filipek, "Flexible Particle System - Start" (2014) — https://www.cppstories.com/2014/04/flexible-particle-system-start/ [read]
- "Flexible Particle System - Renderer Optimizations" (2015) — https://www.cppstories.com/2015/03/flexible-particle-system-renderer/ [read]
- "Flexible Particle System - Summary" (2015) — https://www.cppstories.com/2015/04/flexible-particle-system-summary/ [read]
- Jack Meiners, "Shamans: A 3D turn-based strategy game for the iPad" — https://www.jmeiners.com/shamans/ [read]
- Bevy Hanabi README — https://github.com/djeedai/bevy_hanabi [read]
- Wicked Engine emitted particle shaders/interop — https://github.com/turanszkij/WickedEngine (WickedEngine/shaders/ShaderInterop_EmittedParticle.h, emittedparticle_*CS/VSPs) [read]
- bgfx example 32-particles (CPU sim + transient VB + qsort) — https://github.com/bkaradzic/bgfx/tree/master/examples/32-particles [read]
- bgfx example 24-nbody (compute update + instanced billboards) — https://github.com/bkaradzic/bgfx/tree/master/examples/24-nbody [read]
- NVIDIA GPU Gems 3, Chapter 23, "High-Speed, Off-Screen Particles" — https://developer.nvidia.com/gpugems/gpugems3/part-iv-image-effects/chapter-23-high-speed-screen-particles [read]
- AMD GPUOpen, "Getting the Most Out of Delta Color Compression" — https://gpuopen.com/learn/dcc-overview/ [read]
- Mesa documentation, ANV driver (CCS/INTEL_DEBUG=noccs) — https://docs.mesa3d.org/drivers/anv.html [read]
- Wayland protocol `wl_surface` (damage/frame/commit) — https://wayland.app/protocols/wayland#wl_surface [read]
- Wikipedia DDR4 SDRAM (transfer rates; used for own bandwidth arithmetic) — https://en.wikipedia.org/wiki/DDR4_SDRAM [read]
- Lukas Kalbertodt, "Tauri vs Iced vs egui: Rust GUI framework performance comparison" (2023) — https://lukaskalbertodt.github.io/2023/02/03/tauri-iced-egui-performance-comparison.html [read]
- phisch/layer-shell-wgpu-egui (sctk + wgpu + egui layer-shell backend; GitHub detects no license, treat as all-rights-reserved, read only) — https://github.com/phisch/layer-shell-wgpu-egui [read]
- danyspin97/wpaperd (sctk + wayland-egl + khronos-egl, GPL-3.0+) — https://github.com/danyspin97/wpaperd [read]
- LGFae/swww (own `waybackend` Wayland client, GPL-3.0) — https://github.com/LGFae/swww [read]
- MalpenZibo/iced_layershell (sctk-based iced 0.14 backend, MIT; separate from the waycrate crate used here) — https://github.com/MalpenZibo/iced_layershell [read]
